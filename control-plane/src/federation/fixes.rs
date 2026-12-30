//! What an agent of this machine fixes in iii cloud (§6.2): a deployment that failed, a live
//! environment that is not well, or commits that never left the folder.
//!
//! The `iii-cloud` worker does the work and knows how it goes; this module takes the order that
//! came sealed from the person's browser, keeps which conversation is about what, and puts a
//! fix that is ready live when the person says so. An agent cannot: it stops at "ready".

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use iii_activity::{activity_id, now_ms};
use iii_sdk::{CallRequest, Error};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::remote::{Outcome, failed, refused, refused_with};
use super::{SharedProject, Startable, cloud};
use crate::attention::asked;
use crate::ctx::Ctx;
use crate::started;

const HANDOFF_FN: &str = "iii-cloud::handoff";
const DEPLOY_FN: &str = "iii-cloud::deploy";
const STOP_FN: &str = "iii-cloud::handoff::stop";
const CHECK_AGAIN_FN: &str = "iii-cloud::handoff::check_again";
/// The worker makes a worktree, which fetches the repository, before it answers.
const HANDOFF_TIMEOUT_MS: u64 = 120_000;
/// A deploy merges a pull request and waits for iii cloud to take the push.
const DEPLOY_TIMEOUT_MS: u64 = 10 * 60_000;
/// Taking a fix back waits for one that begins at that moment.
const CANCEL_TIMEOUT_MS: u64 = 30_000;
/// How long the person's request waits for a refusal before it is only "accepted".
const REFUSAL: Duration = Duration::from_secs(5);
/// How long a fix is told of, and how many of one conversation.
const TOLD_MS: i64 = 14 * 24 * 3_600_000;
const TOLD_MAX: usize = 10;
/// How much the fixes of one conversation say of what they changed: a part of the names has 60 KiB.
const CHANGES_BYTES: usize = 40 * 1024;

// --- the order ----------------------------------------------------------------------------------

/// `fix`, beside the message of an order. What this control plane does not know in it is ignored.
#[derive(Debug, PartialEq, Deserialize)]
pub(super) struct Ask {
    cloud_project_id: String,
    environment_id: String,
    about: About,
    #[serde(default)]
    worker: Option<String>,
}

#[derive(Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
struct About {
    deployment_id: Option<String>,
    incident_id: Option<String>,
    errors_since: Option<String>,
    unpublished: bool,
}

impl Ask {
    pub(super) fn read(fix: Value) -> Option<Ask> {
        let ask: Ask = serde_json::from_value(fix).ok()?;
        let about = &ask.about;
        let one = [
            about.deployment_id.is_some(),
            about.incident_id.is_some(),
            about.errors_since.is_some(),
            about.unpublished,
        ];
        let ids = [&ask.cloud_project_id, &ask.environment_id];
        let known = ids
            .into_iter()
            .chain(&about.deployment_id)
            .all(|id| uuid::Uuid::parse_str(id).is_ok());
        let short = [&about.incident_id, &about.errors_since, &ask.worker]
            .into_iter()
            .flatten()
            .all(|text| !text.is_empty() && text.len() <= 128);
        (known && short && one.into_iter().filter(|a| *a).count() == 1).then_some(ask)
    }

    fn kind(&self) -> &'static str {
        match &self.about {
            About {
                deployment_id: Some(_),
                ..
            } => "deploy_fix",
            About {
                unpublished: true, ..
            } => "ready",
            _ => "live_fix",
        }
    }

    /// The `about` of its row.
    fn key(&self) -> String {
        let about = &self.about;
        match (&about.deployment_id, &about.incident_id) {
            (Some(id), _) | (None, Some(id)) => id.clone(),
            _ if about.unpublished => "unpublished".into(),
            _ => errors_of(self.worker.as_deref()),
        }
    }
}

const ERRORS: &str = "errors";

/// The `about` of a row for the errors of a worker: the ones of two workers are two fixes, and may wait
/// in the same conversation.
fn errors_of(worker: Option<&str>) -> String {
    worker.map_or_else(|| ERRORS.into(), |worker| format!("{ERRORS}:{worker}"))
}

/// The worker's code as iii cloud and the page read codes.
pub(crate) fn code_of(code: &str) -> String {
    match code {
        "function_not_found" => "worker_missing".into(),
        "INVALID_REQUEST" => "invalid_input".into(),
        // An answer has them as they are, and a fix says them in lowercase.
        "NOT_CONNECTED" | "NEEDS_BROWSER_SIGN_IN" | "not_connected" | "needs_browser_sign_in" => {
            "signed_out".into()
        }
        code => code
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
            .take(64)
            .collect::<String>()
            .to_lowercase(),
    }
}

/// Hands the order to the worker, in the folder of the project it is linked to. The order was
/// judged already: its grant, its project and the limits of this machine.
pub(super) async fn start(
    ctx: &Arc<Ctx>,
    work_id: &str,
    project: &str,
    provider: &Startable,
    message: &str,
    ask: Ask,
) -> Outcome {
    let Some(path) = cloud::folder_of(ctx, project, &ask.cloud_project_id) else {
        return refused("not_linked");
    };
    let known = ctx.store.with_conn(open_rows).unwrap_or_default();
    let answer = ctx
        .iii
        .call(CallRequest {
            function_id: HANDOFF_FN.into(),
            payload: json!({
                "kind": ask.kind(), "text": message,
                "deployment_id": ask.about.deployment_id, "incident_id": ask.about.incident_id,
                "errors_since": ask.about.errors_since, "worker": ask.worker,
                "target": {
                    "path": path, "project_id": project,
                    "cloud_project_id": ask.cloud_project_id, "environment_id": ask.environment_id,
                },
            }),
            action: None,
            timeout_ms: Some(HANDOFF_TIMEOUT_MS),
        })
        .await;
    let answer = match answer {
        Ok(answer) => answer,
        // Its words stay in the local audit.
        Err(Error::Remote { code, message, .. }) => return refused_with(&code_of(&code), &message),
        Err(_) => return failed("start_failed"),
    };
    let Some(handoff) = answer["id"].as_str() else {
        return failed("start_failed");
    };
    let activity = match answer["session_id"].as_str() {
        Some(session) => activity_id(
            &provider.namespace,
            &provider.provider,
            "agent.session",
            session,
        ),
        None if answer["waits"] == true => no_conversation(handoff),
        None => return failed("start_failed"),
    };
    let now = now_ms();
    let _ = ctx.store.with_tx(|conn| {
        // A conversation that was there keeps the order it began with.
        conn.execute(
            "UPDATE activities SET work_id = ?2 WHERE id = ?1 AND work_id IS NULL",
            params![activity, work_id],
        )?;
        let mut last = match open_rows(conn)?
            .into_iter()
            .find(|r| r.last.handoff_id == handoff)
        {
            Some(row) => {
                forget(conn, &row)?;
                row.last
            }
            None => Last {
                handoff_id: handoff.to_owned(),
                state: "starting".into(),
                ..Last::default()
            },
        };
        // One that was there already did not begin with this order.
        if !known.iter().any(|r| r.last.handoff_id == handoff) {
            last.work_id = Some(work_id.to_owned());
        }
        last.worker = ask.worker.clone();
        last.project = answer["session_id"].is_null().then(|| project.to_owned());
        last.waits_for = serde_json::from_value(answer["waits_for"].clone())
            .ok()
            .map(WaitsFor::known);
        let risk = last.waits_for.as_ref().and_then(|w| w.risk.as_ref());
        // Its agent, or the one it waits for, has a question open: nothing starts before the answer. What
        // that one asks about a risk is not answered here.
        if answer["asks"] == true && risk.is_none() {
            last.state = "asking".into();
        }
        put(
            conn,
            &Row {
                activity: activity.clone(),
                environment: ask.environment_id.clone(),
                about: ask.key(),
                at: now,
                last,
            },
            ask.about.deployment_id.as_deref(),
            ask.about.incident_id.as_deref(),
        )
    });
    ctx.federation.cloud.kick();
    ctx.federation.announce_again();
    // Its place, and what it waits for, is only in what is sealed.
    let state = match answer["waits"] == true {
        true => "queued",
        false => "started",
    };
    Outcome {
        activity_id: Some(activity.clone()),
        ..super::remote::completed(json!({ "state": state, "activity_id": activity }))
    }
}

// --- how it goes ---------------------------------------------------------------------------------

/// What a fix in the queue of its environment waits for, as the worker says it: another agent, and what
/// that one asks. A browser is told the same.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WaitsFor {
    handoff_id: String,
    /// From 1: the first begins when that agent ends.
    position: u32,
    asks: bool,
    /// Of that agent, and not of the fix that waits.
    risk: Option<String>,
    /// Nobody sent that agent its message yet: it is a draft in a chat of this machine.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    draft: bool,
    /// Of the deployment that agent fixes, when it fixes one.
    #[serde(skip_serializing_if = "Option::is_none")]
    deployment_number: Option<u64>,
}

impl WaitsFor {
    fn known(mut self) -> Self {
        self.risk = known_risk(self.risk);
        self
    }
}

/// A risk that iii cloud has words for.
fn known_risk(risk: Option<String>) -> Option<String> {
    risk.filter(|risk| super::names::RISKS.contains(&risk.as_str()))
}

/// The fix that has another failure's fix in it, and what it is about.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FixedBy {
    pub handoff_id: String,
    pub about: String,
}

/// One fix, as `iii-cloud::project::status` says it.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Told {
    pub handoff_id: String,
    pub session_id: String,
    pub environment_id: String,
    pub deployment_id: Option<String>,
    /// Absent when it is about no deployment, or the worker does not know it.
    pub deployment_number: Option<u64>,
    pub incident_id: Option<String>,
    pub about: String,
    pub state: String,
    pub why: Option<String>,
    pub files: u32,
    pub checked_at: Option<String>,
    pub pull_url: Option<String>,
    /// With `working`: it was ready, and its agent is on a message that the person sent since.
    pub on_message: bool,
    pub risk: Option<String>,
    pub check_id: Option<String>,
    pub pull_request: Option<u64>,
    pub commit: Option<String>,
    /// Whether the agent found what broke: `found` or `not_found`. Null when nobody said.
    pub cause: Option<String>,
    /// "Do it for me": it goes live from its review on the page.
    pub review: bool,
    pub worker: Option<String>,
    /// Absent when nothing is before it, and from a worker that does not say it.
    pub waits_for: Option<WaitsFor>,
    /// The ready fix that takes this one along. It comes with `stopped` and `replaced`.
    pub goes_with: Option<String>,
    /// With `failed` and `already_fixed`: the ready fix that fixes this failure too.
    pub fixed_by: Option<FixedBy>,
    /// The fixes that go up with this one, when it is ready.
    pub carries: Vec<String>,
    /// The person's commits that go live with it, and the ones that stay in their folder.
    pub commits: Vec<cloud::Commit>,
    pub leaves_out: Vec<cloud::Commit>,
    /// The messages of its conversation that only asked for another fix, by id.
    pub asides: Vec<String>,
    /// The other conversations where the person asked for it, by session. Empty from a worker that does not say it.
    pub asked_in: Vec<String>,
    #[serde(flatten)]
    pub changed: Changed,
}

/// Commits of the person's, by name.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Commits {
    pub count: usize,
    /// The subjects of the newest three, the newest first.
    pub names: Vec<String>,
}

impl Commits {
    fn of(all: &[cloud::Commit]) -> Option<Self> {
        let named = all
            .iter()
            .take(3)
            .filter_map(|c| super::names::clip(&c.message));
        let names: Vec<String> = named.collect();
        (!names.is_empty()).then_some(Self {
            count: all.len(),
            names,
        })
    }
}

/// What a ready fix changed: the files are git's, and the rest is what its agent said.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Changed {
    /// After what the agent said of, the files it did not, then the person's own. Empty when the worker does
    /// not say it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub changes: Vec<Change>,
    /// The files that are not in `changes`.
    #[serde(skip_serializing_if = "is_zero")]
    pub more_files: u32,
    /// `changed` or `same`: what is ready beside what was when the person last wrote about it. Absent: they wrote
    /// nothing about one that was ready, or the worker does not say it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after_message: Option<String>,
    /// What was ready then and is not there any more: the agent's words, and files with nothing but their names.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub taken_out: Vec<Change>,
}

pub(crate) fn is_zero(number: &u32) -> bool {
    *number == 0
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Change {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub what: Option<String>,
    /// Only the person's own commits changed these files.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub yours: bool,
    pub files: Vec<ChangedFile>,
    /// `seen` (this machine has the test), `said` (only the agent does) or `no`. Absent: nobody said.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tested: Option<String>,
    /// The command, or `run` for the app run here.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub with: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<i64>,
    /// It is not as it was when the person last wrote about the fix: these come first.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub after_message: bool,
    /// The main change, when it is not the first one.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub main: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChangedFile {
    pub file: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub added: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub removed: Option<u32>,
    /// `new` or `deleted`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is: Option<String>,
}

impl Change {
    /// As a browser reads it: what this version does not know of a test is not known.
    pub(crate) fn known(&mut self) {
        self.what = self.what.as_deref().and_then(asked::told);
        let known = ["seen", "said", "no"].contains(&self.tested.as_deref().unwrap_or_default());
        if self.yours || !known {
            (self.tested, self.with, self.at) = (None, None, None);
        }
    }
}

impl Changed {
    /// The fix in one line: the main change, which is the first the agent told of unless another says that it is, and
    /// how many more it did.
    pub(crate) fn in_a_line(&self) -> Option<String> {
        let told = || self.changes.iter().filter(|c| c.what.is_some());
        let main = told().find(|c| c.main).or_else(|| told().next())?;
        let first = crate::started::short(main.what.as_deref()?.trim_end_matches('.'));
        Some(match told().count() - 1 {
            0 => first,
            1 => format!("{first}, and 1 more change"),
            more => format!("{first}, and {more} more changes"),
        })
    }

    fn known(mut self) -> Self {
        let all = self.changes.iter_mut().chain(&mut self.taken_out);
        all.for_each(Change::known);
        self.after_message
            .take_if(|said| !["changed", "same"].contains(&said.as_str()));
        self
    }

    /// Without the agent's words, which are of its conversation; the files and the tests are not.
    fn unsaid(&mut self) {
        let all = self.changes.iter_mut().chain(&mut self.taken_out);
        all.for_each(|change| change.what = None);
    }

    /// As much of it as `room` bytes have: what was taken out goes before the changes do.
    fn within(mut self, room: usize) -> Self {
        let fits = |it: &Self| json!(it).to_string().len() <= room;
        if !fits(&self) {
            self.taken_out = vec![];
        }
        if !fits(&self) {
            self = Self::default();
        }
        self
    }

    pub(crate) fn of(conn: &Connection, handoff: &str) -> rusqlite::Result<Self> {
        let kept: Option<String> = conn
            .prepare_cached("SELECT changes FROM fix_changes WHERE handoff_id = ?1")?
            .query_row([handoff], |r| r.get(0))
            .optional()?;
        let kept = kept.and_then(|kept| serde_json::from_str(&kept).ok());
        Ok(kept.unwrap_or_default())
    }

    /// Beside the row of its fix, and gone with this process: the agent's words are in it.
    fn keep(&self, conn: &Connection, handoff: &str) -> rusqlite::Result<bool> {
        if Self::of(conn, handoff)? == *self {
            return Ok(false);
        }
        conn.prepare_cached(
            "INSERT OR REPLACE INTO fix_changes (handoff_id, changes) VALUES (?1, ?2)",
        )?
        .execute(params![handoff, json!(self).to_string()])?;
        conn.execute(
            "DELETE FROM fix_changes WHERE handoff_id NOT IN
                 (SELECT json_extract(last, '$.handoff_id') FROM fixes)",
            [],
        )?;
        Ok(true)
    }
}

/// Where a fix is told while it waits behind a message that the person did not send yet: that one has no
/// conversation to be found in, and the fix gets its own when it begins.
fn no_conversation(handoff: &str) -> String {
    format!("fix:{handoff}")
}

/// The project here that has this environment. None: no one has it, or two do.
fn project_of(seen: &BTreeMap<String, cloud::Status>, environment: &str) -> Option<String> {
    let has = |status: &cloud::Status| {
        let mut all = status.folders.iter().flat_map(|f| &f.projects);
        all.any(|p| p.environments.iter().any(|e| e.id == environment))
    };
    let mut its = seen.iter().filter(|(_, status)| has(status));
    let (project, _) = its.next()?;
    its.next().is_none().then(|| project.clone())
}

/// What is kept of a fix in `fixes.last`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Last {
    handoff_id: String,
    /// The order of iii cloud that began it.
    #[serde(skip_serializing_if = "Option::is_none")]
    work_id: Option<String>,
    deployment_number: Option<u64>,
    state: String,
    why: Option<String>,
    files: u32,
    checked_at: Option<String>,
    pull_url: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    on_message: bool,
    risk: Option<String>,
    /// The commit that is ready: live, it closes the fix whoever deployed it.
    commit: Option<String>,
    cause: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    review: bool,
    worker: Option<String>,
    waits_for: Option<WaitsFor>,
    goes_with: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fixed_by: Option<FixedBy>,
    carries: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    commits: Option<Commits>,
    #[serde(skip_serializing_if = "Option::is_none")]
    leaves_out: Option<Commits>,
    /// What the agent answered to these messages is not of this fix.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    asides: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    asked_in: Vec<String>,
    deploy: Option<Deploy>,
    /// The project here, while no conversation says it ([`no_conversation`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    project: Option<String>,
}

/// The person's "Deploy the fix".
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Deploy {
    /// `sending`, `sent` or `refused`.
    state: String,
    deployment_id: Option<String>,
    number: Option<u64>,
    /// Why it was refused, as the worker's code in lowercase.
    why: Option<String>,
    /// When the person asked for it. It stays here.
    #[serde(skip_serializing_if = "Option::is_none")]
    at: Option<i64>,
}

struct Row {
    activity: String,
    environment: String,
    about: String,
    at: i64,
    last: Last,
}

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Row> {
    let last: Option<String> = r.get("last")?;
    Ok(Row {
        activity: r.get("activity_id")?,
        environment: r.get("environment_id")?,
        about: r.get("about")?,
        at: r.get("at")?,
        last: last
            .and_then(|l| serde_json::from_str(&l).ok())
            .unwrap_or_default(),
    })
}

/// The fixes that are not live yet, nor put aside.
fn open_rows(conn: &Connection) -> rusqlite::Result<Vec<Row>> {
    conn.prepare_cached(
        "SELECT activity_id, environment_id, about, at, last FROM fixes WHERE closed_at IS NULL",
    )?
    .query_map([], row)?
    .collect()
}

/// Whether a fix is live, or was put aside.
fn is_closed(conn: &Connection, handoff: &str) -> rusqlite::Result<bool> {
    conn.prepare_cached(
        "SELECT 1 FROM fixes WHERE closed_at IS NOT NULL AND json_extract(last, '$.handoff_id') = ?1",
    )?
    .exists([handoff])
}

/// The worker still has it in hand, and it is live or put aside here. Ready with another commit it is work again: the
/// person asked for more in its conversation.
fn is_over(conn: &Connection, fix: &Told) -> rusqlite::Result<bool> {
    let ready = fix.commit.as_deref().filter(|_| fix.state == "ready");
    conn.prepare_cached(
        "SELECT 1 FROM fixes WHERE closed_at IS NOT NULL AND json_extract(last, '$.handoff_id') = ?1
           AND COALESCE(json_extract(last, '$.commit') = ?2, 1)",
    )?
    .exists(params![fix.handoff_id, ready])
}

/// Writes a fix that is in hand: one that was closed and is asked for again is open again.
fn put(
    conn: &Connection,
    row: &Row,
    deployment: Option<&str>,
    incident: Option<&str>,
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO fixes (activity_id, environment_id, about, deployment_id, incident_id, at, last)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT (activity_id, environment_id, about)
         DO UPDATE SET at = excluded.at, last = excluded.last, closed_at = NULL",
        params![
            row.activity,
            row.environment,
            row.about,
            deployment,
            incident,
            row.at,
            json!(row.last).to_string()
        ],
    )
    .map(|_| ())
}

fn forget(conn: &Connection, row: &Row) -> rusqlite::Result<()> {
    conn.execute(
        "DELETE FROM fixes WHERE activity_id = ?1 AND environment_id = ?2 AND about = ?3",
        params![row.activity, row.environment, row.about],
    )
    .map(|_| ())
}

fn set_last(
    conn: &Connection,
    row: &Row,
    last: &Last,
    closed: Option<i64>,
) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE fixes SET last = ?4, closed_at = ?5
          WHERE activity_id = ?1 AND environment_id = ?2 AND about = ?3",
        params![
            row.activity,
            row.environment,
            row.about,
            json!(last).to_string(),
            closed
        ],
    )
    .map(|_| ())
}

const STATES: [&str; 6] = [
    "starting", "working", "asking", "ready", "failed", "stopped",
];

/// Puts what the worker says beside what was known, and gives whether something moved. `began` is
/// when it was asked: a fix that came after is not missing from the answer.
pub(super) fn keep(
    conn: &Connection,
    told: &[Told],
    seen: &BTreeMap<String, cloud::Status>,
    began: i64,
) -> rusqlite::Result<bool> {
    let mut moved = false;
    let known = open_rows(conn)?;
    let mut in_hand: HashSet<&str> = HashSet::new();
    for fix in told.iter().filter(|f| STATES.contains(&f.state.as_str())) {
        in_hand.insert(&fix.handoff_id);
        let before = known.iter().find(|r| r.last.handoff_id == fix.handoff_id);
        let session: Option<String> = conn
            .prepare_cached(
                "SELECT id FROM activities WHERE kind = 'agent.session' AND external_id = ?1",
            )?
            .query_row([&fix.session_id], |r| r.get(0))
            .optional()?;
        let at = session
            .map(|activity| (activity, None))
            .or_else(|| before.map(|b| (b.activity.clone(), b.last.project.clone())))
            .or_else(|| {
                let project = project_of(seen, &fix.environment_id)?;
                let nowhere = fix.session_id.is_empty();
                nowhere.then(|| (no_conversation(&fix.handoff_id), Some(project)))
            });
        let Some((activity, project)) = at else {
            continue;
        };
        // A refusal is of the check that was sent: it ends when the agent works on it again.
        let still = |b: &Last| {
            fix.state == "ready" && (&b.checked_at, &b.commit) == (&fix.checked_at, &fix.commit)
        };
        // What went up already does not go again, whoever put it there.
        let mut carries = fix.carries.clone();
        carries.retain(|id| !is_closed(conn, id).unwrap_or_default());
        let last = Last {
            handoff_id: fix.handoff_id.clone(),
            work_id: before.and_then(|b| b.last.work_id.clone()),
            deployment_number: fix
                .deployment_number
                .or_else(|| before.and_then(|b| b.last.deployment_number)),
            state: fix.state.clone(),
            why: fix.why.as_deref().map(code_of),
            files: fix.files,
            checked_at: fix.checked_at.clone(),
            pull_url: fix.pull_url.clone(),
            on_message: fix.on_message,
            risk: known_risk(fix.risk.clone()),
            commit: fix.commit.clone(),
            cause: fix
                .cause
                .clone()
                .filter(|cause| ["found", "not_found"].contains(&cause.as_str())),
            review: fix.review,
            // An earlier version of the worker does not say it.
            worker: fix
                .worker
                .clone()
                .or_else(|| before.and_then(|b| b.last.worker.clone())),
            waits_for: fix.waits_for.clone().map(WaitsFor::known),
            goes_with: fix.goes_with.clone(),
            fixed_by: fix.fixed_by.clone(),
            carries,
            commits: Commits::of(&fix.commits),
            leaves_out: Commits::of(&fix.leaves_out),
            asides: fix.asides.clone(),
            asked_in: fix.asked_in.clone(),
            deploy: before.and_then(|b| {
                let deploy = b.last.deploy.clone();
                deploy.filter(|d| d.state != "refused" || still(&b.last))
            }),
            project,
        };
        match before {
            Some(b) if b.activity == activity && b.last == last => {
                moved |= fix.changed.clone().known().keep(conn, &fix.handoff_id)?;
                continue;
            }
            Some(b) if b.activity == activity => set_last(conn, b, &last, None)?,
            _ => {
                if is_over(conn, fix)? {
                    continue;
                }
                if let Some(b) = before {
                    // It waited for one conversation and began in another.
                    forget(conn, b)?;
                }
                let row = Row {
                    activity,
                    environment: fix.environment_id.clone(),
                    about: match fix.about.as_str() {
                        "" | ERRORS => errors_of(fix.worker.as_deref()),
                        about => about.to_owned(),
                    },
                    at: before.map_or(began, |b| b.at),
                    last,
                };
                put(
                    conn,
                    &row,
                    fix.deployment_id.as_deref(),
                    fix.incident_id.as_deref(),
                )?;
            }
        }
        fix.changed.clone().known().keep(conn, &fix.handoff_id)?;
        moved = true;
    }
    for row in open_rows(conn)? {
        let mut last = row.last.clone();
        let mut closed = None;
        let gone = row.at < began && !in_hand.contains(last.handoff_id.as_str());
        if let Some(live) = live(seen, &row) {
            closed = Some(now_ms());
            last.deploy = Some(Deploy {
                state: "sent".into(),
                deployment_id: Some(live.id.clone()),
                number: Some(live.number.into()),
                ..Deploy::default()
            });
        } else if let Some(deploy) = last.deploy.as_mut().filter(|d| {
            // This control plane stopped before the worker answered.
            d.state == "sending"
                && d.at
                    .is_none_or(|at| at + DEPLOY_TIMEOUT_MS as i64 + 60_000 < began)
        }) {
            (deploy.state, deploy.why) = ("refused".into(), Some("no_answer".into()));
        } else if gone && !matches!(last.state.as_str(), "failed" | "stopped") {
            // Another one took its place in that environment.
            (last.state, last.why) = ("stopped".into(), Some("replaced".into()));
            last.waits_for = None;
            last.carries.clear();
        }
        if last != row.last {
            set_last(conn, &row, &last, closed)?;
            moved = true;
        }
    }
    Ok(moved)
}

/// The deployment that has the commit of a fix live, whoever put it there.
fn live<'a>(seen: &'a BTreeMap<String, cloud::Status>, row: &Row) -> Option<&'a cloud::Live> {
    let commit = row.last.commit.as_deref()?;
    seen.values()
        .flat_map(|s| &s.folders)
        .flat_map(|f| &f.projects)
        .flat_map(|p| &p.environments)
        .filter(|e| e.id == row.environment)
        .filter_map(|e| e.current.as_ref())
        .find(|live| {
            live.sha.as_deref() == Some(commit)
                || live.pull_head.as_deref() == Some(commit)
                || live.commits.iter().any(|c| c.sha == commit)
        })
}

/// What a browser is told of a fix, sealed (§6.2.5).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct Entry {
    /// What `waits_for` points to, and what takes it out of the queue.
    handoff_id: String,
    /// The order of iii cloud that began it: absent when it began on this machine.
    #[serde(skip_serializing_if = "Option::is_none")]
    work_id: Option<String>,
    environment_id: String,
    deployment_id: Option<String>,
    /// The number of that deployment, for a browser that no longer lists it.
    #[serde(skip_serializing_if = "Option::is_none")]
    deployment_number: Option<u64>,
    incident_id: Option<String>,
    /// `errors` or `unpublished`, when it is about neither of the two.
    #[serde(skip_serializing_if = "Option::is_none")]
    about: Option<String>,
    state: String,
    why: Option<String>,
    files: u32,
    checked_at: Option<String>,
    pull_url: Option<String>,
    /// With `working`: what it says it changed, and its pull request, are of what was ready when the
    /// person wrote.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    on_message: bool,
    /// "Do it for me": the person reads what goes live, and what it creates, before it does.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    review: bool,
    /// Why it asks: the log gives orders. Null for an ordinary question.
    risk: Option<String>,
    /// Once it is over, what its agent said last of it, before the next request of the conversation:
    /// with the chat on, as the last sentence of any work.
    #[serde(skip_serializing_if = "Option::is_none")]
    line: Option<String>,
    /// The worker of the app it is about, when the order named one.
    #[serde(skip_serializing_if = "Option::is_none")]
    worker: Option<String>,
    /// While it is in the queue behind another agent.
    #[serde(skip_serializing_if = "Option::is_none")]
    waits_for: Option<WaitsFor>,
    /// The ready fix that takes it along: this one has no press of its own.
    #[serde(skip_serializing_if = "Option::is_none")]
    goes_with: Option<String>,
    /// With `failed` and `already_fixed`: the ready fix that fixes this failure too.
    #[serde(skip_serializing_if = "Option::is_none")]
    fixed_by: Option<FixedBy>,
    /// The fixes that its press puts live with it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    carries: Vec<String>,
    /// When it is ready: the person's commits that its press puts live (of `unpublished`), and the ones that stay in
    /// their folder.
    #[serde(skip_serializing_if = "Option::is_none")]
    commits: Option<Commits>,
    #[serde(skip_serializing_if = "Option::is_none")]
    leaves_out: Option<Commits>,
    /// The other conversations where the person asked for it, by activity: each shows it too.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) asked_in: Vec<String>,
    /// What it changed, when it is ready or goes with one.
    #[serde(flatten)]
    changed: Changed,
    /// Absent until the person asks for it.
    #[serde(skip_serializing_if = "Option::is_none")]
    deploy: Option<Deploy>,
}

/// The deployment that the last fix of a conversation went in and when, once none of its fixes waits.
pub(crate) fn deployed_as(conn: &Connection, activity: &str) -> rusqlite::Result<Option<Value>> {
    let newest: Option<(Option<i64>, Option<String>)> = conn
        .prepare_cached(
            "SELECT closed_at, last FROM fixes WHERE activity_id = ?1
             ORDER BY closed_at IS NOT NULL, closed_at DESC LIMIT 1",
        )?
        .query_row([activity], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    let Some((Some(at), Some(last))) = newest else {
        return Ok(None);
    };
    let last: Last = serde_json::from_str(&last).unwrap_or_default();
    let sent = last.deploy.filter(|d| d.state == "sent");
    Ok(sent
        .and_then(|d| d.number)
        .map(|number| json!({ "number": number, "at": at })))
}

/// The deployment that the last work of a conversation went out in, for good: of the work that goes on in it, or
/// that the person asked for there. None: that one is not over, or was put aside. It says what the machine sent, and
/// not that it was ever live, which iii cloud knows.
fn last_out(conn: &Connection, activity: &str) -> rusqlite::Result<Option<(String, Value)>> {
    let newest: Option<(Row, bool)> = conn
        .prepare_cached(
            "SELECT activity_id, environment_id, about, at, last, closed_at FROM fixes f
              WHERE activity_id = ?1
                 OR EXISTS (SELECT 1 FROM activities a, json_each(f.last, '$.asked_in') s
                             WHERE a.id = ?1 AND s.value = a.external_id)
              ORDER BY at DESC, rowid DESC LIMIT 1",
        )?
        .query_row([activity], |r| {
            Ok((row(r)?, r.get::<_, Option<i64>>("closed_at")?.is_some()))
        })
        .optional()?;
    let Some((row, true)) = newest else {
        return Ok(None);
    };
    let sent = row.last.deploy.filter(|d| d.state == "sent");
    let Some((id, number)) = sent.and_then(|d| Some((d.deployment_id?, d.number?))) else {
        return Ok(None);
    };
    let fix = row.about != "unpublished";
    let out = json!({ "deployment_id": id, "number": number, "environment_id": row.environment, "fix": fix });
    Ok(Some((row.environment, out)))
}

/// The same, with the project of iii cloud it is in, when a folder of the conversation's project has it.
pub(crate) fn went_out(ctx: &Ctx, activity: &Value) -> crate::store::Result<Option<Value>> {
    let id = activity["id"].as_str().unwrap_or_default();
    let Some((environment, mut out)) = ctx.store.with_conn(|conn| last_out(conn, id))? else {
        return Ok(None);
    };
    let status = activity["project_id"]
        .as_str()
        .and_then(|project| cloud::of(ctx, project));
    let mut projects = status
        .iter()
        .flat_map(|s| &s.folders)
        .flat_map(|f| &f.projects);
    if let Some(project) = projects.find(|p| p.environments.iter().any(|e| e.id == environment)) {
        out["cloud_project_id"] = json!(project.id);
    }
    Ok(Some(out))
}

/// The conversations that have a fix of the last 14 days.
pub(crate) fn conversations(conn: &Connection, now: i64) -> rusqlite::Result<HashSet<String>> {
    conn.prepare_cached("SELECT DISTINCT activity_id FROM fixes WHERE at >= ?1")?
        .query_map([now - TOLD_MS], |r| r.get(0))?
        .collect()
}

/// The conversations of these sessions that the person's browser opens: of a shared project, or of the whole machine
/// and begun in iii cloud.
fn conversations_of(
    conn: &Connection,
    projects: &BTreeMap<String, SharedProject>,
    sessions: &BTreeSet<&String>,
) -> rusqlite::Result<HashMap<String, String>> {
    let mut statement = conn.prepare_cached(
        "SELECT a.external_id, a.id, a.project_id,
                EXISTS (SELECT 1 FROM chat_scopes s WHERE s.activity_id = a.id AND s.created_by = 'cloud'
                        AND s.scope <> 'project')
         FROM activities a
         WHERE a.kind = 'agent.session' AND a.external_id IN (SELECT value FROM json_each(?1))",
    )?;
    let rows = statement.query_map([json!(sessions).to_string()], |r| {
        let shared = r
            .get::<_, Option<String>>(2)?
            .is_some_and(|project| projects.contains_key(&project));
        Ok((shared || r.get(3)?).then_some((r.get(0)?, r.get(1)?)))
    })?;
    rows.filter_map(Result::transpose).collect()
}

/// The fixes of the last 14 days by the work of the shared projects, the newest first. Of one
/// conversation, the last ten and every one that waits: a queue has no hole in it. `said` is `None`
/// with the chat off.
pub(super) fn shown(
    conn: &Connection,
    projects: &BTreeMap<String, SharedProject>,
    said: Option<&started::State>,
    now: i64,
) -> rusqlite::Result<Vec<(String, Vec<Entry>)>> {
    let mut statement = conn.prepare_cached(
        "SELECT f.activity_id, f.environment_id, f.about, f.at, f.last, f.deployment_id, f.incident_id,
                COALESCE(a.project_id, json_extract(f.last, '$.project')) AS project_id
         FROM fixes f LEFT JOIN activities a ON a.id = f.activity_id
         WHERE f.at >= ?1 ORDER BY f.at DESC, f.about",
    )?;
    let rows = statement
        .query_map([now - TOLD_MS], |r| {
            Ok((
                row(r)?,
                r.get::<_, Option<String>>("deployment_id")?,
                r.get::<_, Option<String>>("incident_id")?,
                r.get::<_, Option<String>>("project_id")?
                    .unwrap_or_default(),
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let sessions = rows.iter().flat_map(|(row, ..)| &row.last.asked_in);
    let asked_in = conversations_of(conn, projects, &sessions.collect())?;
    let mut out: Vec<(String, Vec<Entry>)> = vec![];
    for (row, deployment_id, incident_id, project) in rows {
        if !projects.contains_key(&project) {
            continue;
        }
        let at = match out
            .iter()
            .position(|(activity, _)| *activity == row.activity)
        {
            Some(at) => at,
            None => {
                out.push((row.activity.clone(), vec![]));
                out.len() - 1
            }
        };
        let last = row.last;
        let others = out[at].1.iter().filter(|e| e.waits_for.is_none()).count();
        if last.waits_for.is_none() && others == TOLD_MAX {
            continue;
        }
        let about = match row.about.starts_with(ERRORS) {
            true => ERRORS.into(),
            false => row.about,
        };
        // The fixes of a conversation go in one piece, with room for it: the newest say what they
        // changed first.
        let used = |entry: &Entry| json!(entry.changed).to_string().len();
        let used: usize = out[at].1.iter().map(used).sum();
        let mut changed = Changed::of(conn, &last.handoff_id)?;
        if said.is_none() {
            changed.unsaid();
        }
        let in_a_line = changed.in_a_line().filter(|_| last.state == "ready");
        changed = changed.within(CHANGES_BYTES.saturating_sub(used));
        let over = ["ready", "failed", "stopped"].contains(&last.state.as_str());
        // One that is ready says what it changed. The last thing its agent said may be of anything.
        let line = in_a_line.or_else(|| {
            said.filter(|_| over)
                .and_then(|said| said.said_of_fix(&row.activity, &last.handoff_id, &last.asides))
        });
        let asked_in = last.asked_in.iter().filter_map(|id| asked_in.get(id));
        let asked_in = asked_in.filter(|id| **id != row.activity).cloned();
        out[at].1.push(Entry {
            line,
            asked_in: asked_in.collect(),
            handoff_id: last.handoff_id,
            work_id: last.work_id,
            environment_id: row.environment,
            about: (deployment_id.is_none() && incident_id.is_none()).then_some(about),
            deployment_id,
            deployment_number: last.deployment_number,
            incident_id,
            state: last.state,
            why: last.why,
            files: last.files,
            checked_at: last.checked_at,
            pull_url: last.pull_url,
            on_message: last.on_message,
            review: last.review,
            risk: last.risk,
            worker: last.worker,
            waits_for: last.waits_for,
            goes_with: last.goes_with,
            fixed_by: last.fixed_by,
            carries: last.carries,
            commits: last.commits,
            leaves_out: last.leaves_out,
            changed,
            deploy: last.deploy.map(|d| Deploy { at: None, ..d }),
        });
    }
    Ok(out)
}

// --- taking one back -----------------------------------------------------------------------------

/// Where a fix is told, and the project it is of.
pub(crate) fn conversation_of(ctx: &Ctx, handoff: &str) -> Option<(String, Option<String>)> {
    ctx.store
        .with_conn(|conn| {
            conn.query_row(
                "SELECT f.activity_id, COALESCE(a.project_id, json_extract(f.last, '$.project'))
                 FROM fixes f LEFT JOIN activities a ON a.id = f.activity_id
                 WHERE json_extract(f.last, '$.handoff_id') = ?1",
                [handoff],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
        })
        .ok()
        .flatten()
}

/// The environment and the `about` of a fix of this conversation: with them, a deploy is of that one only.
pub(crate) fn place_of(ctx: &Ctx, activity: &str, handoff: &str) -> Option<(String, String)> {
    ctx.store
        .with_conn(|conn| {
            conn.query_row(
                "SELECT environment_id, about FROM fixes
                  WHERE activity_id = ?1 AND json_extract(last, '$.handoff_id') = ?2",
                [activity, handoff],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
        })
        .ok()
        .flatten()
}

/// Ends a fix nobody works on: one of the queue of its environment, or one that asked or did not get there.
/// One whose agent is at work is refused: for that there is the stop of the conversation.
pub(super) async fn cancel(ctx: &Ctx, handoff: &str) -> Result<(), &'static str> {
    let answer = ctx
        .iii
        .call(CallRequest {
            function_id: STOP_FN.into(),
            payload: json!({ "id": handoff, "waiting": true }),
            action: None,
            timeout_ms: Some(CANCEL_TIMEOUT_MS),
        })
        .await;
    // Asked again also when it was refused: what the browser shows of it is not so any more.
    ctx.federation.cloud.kick();
    match answer {
        Ok(_) => Ok(()),
        Err(Error::Remote { code, .. }) => Err(match code_of(&code).as_str() {
            "not_waiting" => "not_waiting",
            "worker_missing" => "worker_missing",
            _ => "failed",
        }),
        Err(_) => Err("failed"),
    }
}

/// Where the person pressed "Ask to check it again". The worker goes by it: the fix does what it needs to
/// with no OK until it is checked, and that is for the person alone to renew.
pub(crate) enum Press {
    /// A page of this machine's console.
    Page,
    /// Their browser, in iii cloud: the command that brought it, and the project of the fix.
    Cloud { command: String, project: String },
    /// Any other call of theirs: the agent is asked, and nothing is renewed.
    Other,
}

/// "Ask to check it again", of the fix that waits there: the worker tells its agent `why` the deploy was
/// refused, once however many times it is pressed.
pub(crate) async fn check_again(
    ctx: &Ctx,
    (activity, environment, about): (&str, &str, &str),
    why: &str,
    press: Press,
) -> Result<(), &'static str> {
    let handoff: Option<String> = ctx
        .store
        .with_conn(|conn| {
            conn.query_row(
                "SELECT json_extract(last, '$.handoff_id') FROM fixes
                  WHERE activity_id = ?1 AND environment_id = ?2 AND about = ?3 AND closed_at IS NULL",
                [activity, environment, about],
                |r| r.get(0),
            )
            .optional()
        })
        .map_err(|_| "not_sent")?;
    let mut payload = json!({ "handoff_id": handoff.ok_or("not_ready")?, "why": why });
    match press {
        Press::Page => payload["from"] = json!("machine"),
        Press::Cloud { command, project } => {
            payload["from"] = json!("cloud");
            payload["order"] =
                json!({ "work_id": crate::order::check(&command), "project_id": project });
        }
        Press::Other => {}
    }
    let answer = ctx
        .iii
        .call(CallRequest {
            function_id: CHECK_AGAIN_FN.into(),
            payload,
            action: None,
            timeout_ms: Some(CANCEL_TIMEOUT_MS),
        })
        .await;
    ctx.federation.cloud.kick();
    match answer {
        Ok(_) => Ok(()),
        Err(Error::Remote { code, .. }) if code == "NOT_READY" => Err("not_ready"),
        Err(_) => Err("not_sent"),
    }
}

// --- "Deploy the fix" -------------------------------------------------------------------------------

/// Puts the fix of a conversation live (§6.2.6): only what the worker says is ready now, and one
/// deploy however many times it is asked for. `Ok`: it is on its way, or was before. With a `commit`, that
/// one goes or none does.
pub(crate) async fn deploy(
    ctx: &Arc<Ctx>,
    activity: &str,
    (environment, about, commit): (Option<&str>, Option<&str>, Option<&str>),
) -> Result<(), String> {
    let rows: Vec<(Row, bool)> = ctx
        .store
        .with_conn(|conn| {
            conn.prepare_cached(
                "SELECT activity_id, environment_id, about, at, last, closed_at FROM fixes
                  WHERE activity_id = ?1 AND (?2 IS NULL OR environment_id = ?2)
                    AND (?3 IS NULL OR about = ?3) ORDER BY at DESC",
            )?
            .query_map(params![activity, environment, about], |r| {
                Ok((row(r)?, r.get::<_, Option<i64>>("closed_at")?.is_some()))
            })?
            .collect()
        })
        .map_err(|_| "failed")?;
    let state = |r: &Row| r.last.deploy.as_ref().map(|d| d.state.clone());
    let ready: Vec<&Row> = rows
        .iter()
        .filter(|(r, closed)| {
            !closed && r.last.state == "ready" && state(r).as_deref() != Some("sending")
        })
        .map(|(r, _)| r)
        .collect();
    let row = match ready[..] {
        [one] => one,
        [] if rows
            .iter()
            .any(|(r, _)| matches!(state(r).as_deref(), Some("sending" | "sent"))) =>
        {
            return Ok(());
        }
        [] => {
            let now = cloud::fixes_now(ctx).await?;
            let theirs = |f: &Told| rows.iter().any(|(r, _)| r.last.handoff_id == f.handoff_id);
            let on_message = now.iter().any(|f| f.on_message && theirs(f));
            return Err(if on_message { ON_MESSAGE } else { "not_ready" }.into());
        }
        _ => return Err("invalid_input".into()),
    };
    // The check may have grown old since the last read: the worker says which one passed.
    let now = cloud::fixes_now(ctx).await?;
    if on_message(&now, &row.last.handoff_id) {
        return Err(ON_MESSAGE.into());
    }
    let fix = now
        .into_iter()
        .find(|f| f.handoff_id == row.last.handoff_id && f.state == "ready")
        .filter(|f| commit.is_none_or(|commit| f.commit.as_deref() == Some(commit)))
        .ok_or("not_ready")?;
    let check = fix.check_id.ok_or("not_ready")?;
    let going = Last {
        deploy: Some(Deploy {
            state: "sending".into(),
            at: Some(now_ms()),
            ..Deploy::default()
        }),
        // What goes is what the worker has ready now, and what goes is over.
        commit: fix.commit.clone().or(row.last.commit.clone()),
        ..row.last.clone()
    };
    let mine = ctx
        .store
        .with_tx(|conn| {
            conn.execute(
                "UPDATE fixes SET last = ?4
                  WHERE activity_id = ?1 AND environment_id = ?2 AND about = ?3 AND closed_at IS NULL
                    AND COALESCE(json_extract(last, '$.deploy.state'), '') <> 'sending'",
                params![row.activity, row.environment, row.about, json!(going).to_string()],
            )
        })
        .map_err(|_| "failed")?;
    if mine == 0 {
        return Ok(());
    }
    ctx.federation.announce_again();
    let payload =
        json!({ "handoff_id": fix.handoff_id, "check_id": check, "pr": fix.pull_request });
    let mut sending = tokio::spawn(send(ctx.clone(), going.handoff_id, payload));
    match tokio::time::timeout(REFUSAL, &mut sending).await {
        Ok(Ok(Err(code))) => Err(code),
        _ => Ok(()),
    }
}

/// Why a press is not taken while the agent is on a message that the person sent it. Whoever asked reads `not_ready`,
/// and [`ON_MESSAGE_SAYS`] where words go.
pub(crate) const ON_MESSAGE: &str = "on_message";
pub(crate) const ON_MESSAGE_SAYS: &str = "Your agent is still on your message.";

fn on_message(now: &[Told], handoff: &str) -> bool {
    now.iter().any(|f| f.handoff_id == handoff && f.on_message)
}

/// The deploy itself, which goes on when nobody waits for it.
async fn send(ctx: Arc<Ctx>, handoff: String, payload: Value) -> Result<(), String> {
    let answer = ctx
        .iii
        .call(CallRequest {
            function_id: DEPLOY_FN.into(),
            payload,
            action: None,
            timeout_ms: Some(DEPLOY_TIMEOUT_MS),
        })
        .await;
    let (said, result) = match answer {
        Ok(deploy) => (
            Some(Deploy {
                state: "sent".into(),
                deployment_id: deploy["id"].as_str().map(str::to_owned),
                number: deploy["number"].as_u64(),
                ..Deploy::default()
            }),
            Ok(()),
        ),
        Err(error) => {
            let code = match error {
                Error::Remote { code, .. } => code_of(&code),
                _ => "no_answer".into(),
            };
            // They wrote to its agent a moment before the press: nothing was tried, and it waits for them again as it did.
            let wrote = code == "not_ready"
                && cloud::fixes_now(&ctx)
                    .await
                    .is_ok_and(|now| on_message(&now, &handoff));
            match wrote {
                true => (None, Err(ON_MESSAGE.to_owned())),
                false => (
                    Some(Deploy {
                        state: "refused".into(),
                        why: Some(code.clone()),
                        ..Deploy::default()
                    }),
                    Err(code),
                ),
            }
        }
    };
    let _ = ctx.store.with_tx(|conn| {
        let rows = open_rows(conn)?;
        let Some(row) = rows.iter().find(|r| r.last.handoff_id == handoff) else {
            return Ok(());
        };
        let closed = result.is_ok().then(now_ms);
        let last = Last {
            deploy: said,
            ..row.last.clone()
        };
        set_last(conn, row, &last, closed)
    });
    ctx.federation.cloud.kick();
    ctx.federation.announce_again();
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENV: &str = "e0000000-0000-4000-8000-000000000001";
    const SHOP: &str = "a0000000-0000-4000-8000-000000000001";
    const D41: &str = "d0000000-0000-4000-8000-000000000041";

    #[test]
    fn an_order_says_one_thing_to_fix_and_what_is_new_in_it_is_ignored() {
        let read = |about: Value, worker: Value| {
            Ask::read(
                json!({ "cloud_project_id": SHOP, "environment_id": ENV, "about": about,
                "worker": worker, "later": [1] }),
            )
        };
        for (about, kind, key) in [
            (json!({ "deployment_id": D41 }), "deploy_fix", D41),
            (
                json!({ "incident_id": "i1", "kind": "worker_crashloop" }),
                "live_fix",
                "i1",
            ),
            (
                json!({ "errors_since": "2026-12-22T10:00:00Z" }),
                "live_fix",
                "errors",
            ),
            (json!({ "unpublished": true }), "ready", "unpublished"),
        ] {
            let ask = read(about.clone(), Value::Null).unwrap_or_else(|| panic!("{about}"));
            assert_eq!((ask.kind(), ask.key().as_str()), (kind, key));
        }
        for about in [
            json!({}),
            json!({ "unpublished": false }),
            json!({ "incident_id": "" }),
            json!({ "deployment_id": "41" }),
            json!({ "deployment_id": D41, "incident_id": "i1" }),
        ] {
            assert_eq!(read(about.clone(), Value::Null), None, "{about}");
        }
        assert_eq!(
            read(json!({ "unpublished": true }), json!("w".repeat(200))),
            None
        );
    }

    #[test]
    fn a_code_of_the_worker_is_only_a_code() {
        assert_eq!(code_of("VALUES_CHANGED"), "values_changed");
        for code in ["NOT_CONNECTED", "not_connected", "needs_browser_sign_in"] {
            assert_eq!(code_of(code), "signed_out");
        }
        assert_eq!(code_of("function_not_found"), "worker_missing");
        assert_eq!(code_of("no file /home/ada/shop"), "nofilehomeadashop");
    }

    fn store() -> crate::store::Store {
        crate::store::Store::open_in_memory().unwrap()
    }

    fn agent(conn: &Connection, external: &str, project: &str) {
        conn.execute(
            "INSERT INTO activities (id, namespace, provider, kind, external_id, name, project_id, desired_state,
                                     observed_state, health, updated_at)
             VALUES (?1, 'default', 'harness', 'agent.session', ?1, 'n', ?2, 'running', 'running', 'unknown', 1)",
            [external, project],
        )
        .unwrap();
    }

    fn told(handoff: &str, session: &str, state: &str) -> Told {
        Told {
            handoff_id: handoff.into(),
            session_id: session.into(),
            environment_id: ENV.into(),
            deployment_id: Some(D41.into()),
            about: D41.into(),
            state: state.into(),
            ..Told::default()
        }
    }

    fn all(conn: &Connection) -> Value {
        all_with(conn, true)
    }

    fn all_with(conn: &Connection, chat: bool) -> Value {
        let project = SharedProject {
            name: "x".into(),
            since_seq: 0,
            since_at: None,
        };
        let projects = BTreeMap::from([("p1".to_owned(), project)]);
        let said = started::State::default();
        json!(
            shown(conn, &projects, chat.then_some(&said), now_ms())
                .unwrap()
                .into_iter()
                .collect::<BTreeMap<_, _>>()
        )
    }

    /// A deployment that is live in `ENV` with this commit.
    fn live_with(sha: &str) -> BTreeMap<String, cloud::Status> {
        let status = serde_json::from_value(json!({ "folders": [{ "projects": [{ "id": SHOP,
            "environments": [{ "id": ENV, "current": { "id": "d43", "number": 43, "sha": sha } }] }] }] }))
        .unwrap();
        [("p1".to_owned(), status)].into()
    }

    #[test]
    fn a_fix_follows_the_worker_and_ends_when_its_commit_is_live_or_another_takes_its_place() {
        let store = store();
        let none = BTreeMap::new();
        store
            .with_tx(|c| {
                for (id, project) in [("s1", "p1"), ("s2", "p1"), ("s3", "hidden")] {
                    agent(c, id, project);
                }
                let now = now_ms();
                // One the page of the worker began is known from its answer, and one nobody shares is not told.
                let first = [told("h1", "s1", "working"), told("h3", "s3", "working")];
                assert!(keep(c, &first, &none, now)?);
                assert!(
                    !keep(c, &first, &none, now)?,
                    "the same answer moves nothing"
                );
                let said = all(c);
                assert_eq!(said.as_object().unwrap().len(), 1, "{said}");
                assert_eq!(said["s1"][0]["state"], "working");
                assert_eq!(said["s1"][0]["deployment_id"], D41);

                // It waited for the chat of another and got one of its own: one row, and it moved.
                assert!(keep(c, &[told("h1", "s2", "working")], &none, now)?);
                assert_eq!(
                    all(c).as_object().unwrap().keys().collect::<Vec<_>>(),
                    ["s2"]
                );

                // An answer asked for before the order says nothing of it.
                assert!(!keep(c, &[], &none, now - 60_000)?);
                assert_eq!(all(c)["s2"][0]["state"], "working");
                Ok(())
            })
            .unwrap();
        store
            .with_tx(|c| {
                let now = now_ms() + 1;
                let mut ready = told("h1", "s2", "ready");
                (ready.commit, ready.risk) = (Some("abc".into()), Some("a new kind".into()));
                assert!(keep(
                    c,
                    std::slice::from_ref(&ready),
                    &live_with("other"),
                    now
                )?);
                let said = all(c);
                assert_eq!(
                    (&said["s2"][0]["state"], &said["s2"][0]["risk"]),
                    (&json!("ready"), &Value::Null)
                );
                // The person merged its pull request on GitHub: it is live, and stays so.
                assert!(keep(
                    c,
                    std::slice::from_ref(&ready),
                    &live_with("abc"),
                    now
                )?);
                let deploy = all(c)["s2"][0]["deploy"].clone();
                assert_eq!(
                    (&deploy["state"], &deploy["number"]),
                    (&json!("sent"), &json!(43))
                );
                assert_eq!(deployed_as(c, "s2")?.unwrap()["number"], 43);
                assert!(!keep(
                    c,
                    std::slice::from_ref(&ready),
                    &live_with("abc"),
                    now
                )?);
                assert!(!keep(c, &[], &none, now)?, "what is live is not replaced");
                assert_eq!(all(c)["s2"][0]["state"], "ready");

                // The person asks for more in its conversation: the same work, and what is new waits for them
                // (D-211). Until it is ready, and with nothing said of its commit, it is what is live.
                let waits = |c: &Connection| {
                    Ok::<_, rusqlite::Error>(
                        open_rows(c)?.iter().filter(|r| r.activity == "s2").count(),
                    )
                };
                for state in ["working", "ready"] {
                    assert!(!keep(
                        c,
                        &[told("h1", "s2", state)],
                        &live_with("abc"),
                        now
                    )?);
                }
                assert_eq!(waits(c)?, 0);
                let mut more = ready.clone();
                more.commit = Some("def".into());
                assert!(keep(c, &[more], &live_with("abc"), now)?);
                assert_eq!(deployed_as(c, "s2")?, None, "it waits for the person again");
                let said = all(c)["s2"].clone();
                assert_eq!((waits(c)?, said.as_array().unwrap().len()), (1, 1));
                assert_eq!(
                    (&said[0]["state"], said[0].get("deploy")),
                    (&json!("ready"), None)
                );
                assert!(keep(c, &[], &live_with("def"), now)?);
                assert_eq!(waits(c)?, 0);

                // Another one took the place of one that was still at it.
                assert!(keep(c, &[told("h4", "s1", "working")], &none, now)?);
                assert!(keep(c, &[], &none, now + 1)?);
                let gone = all(c)["s1"][0].clone();
                assert_eq!(
                    (&gone["state"], &gone["why"]),
                    (&json!("stopped"), &json!("replaced"))
                );
                Ok(())
            })
            .unwrap();
        // Its details say it, above the answer that still asks for the deploy (D-220).
        let detail = |id: &str| crate::queries::get(&store, id, None).unwrap().unwrap();
        assert_eq!(detail("s2")["activity"]["deployed_as"]["number"], 43);
        assert_eq!(detail("s1")["activity"].get("deployed_as"), None);
    }

    /// D-317: the conversation of a work that went out, and the one it was asked for in, say it for good, however many
    /// deployments come after it. What is newer in the conversation is what there is to say.
    #[test]
    fn a_conversation_knows_the_deployment_its_last_work_went_out_in() {
        let store = store();
        let none = BTreeMap::new();
        let now = now_ms();
        store
            .with_tx(|c| {
                for id in ["s1", "s2", "s3"] {
                    agent(c, id, "p1");
                }
                let mut work = told("h1", "s1", "ready");
                work.about = "unpublished".into();
                (work.commit, work.asked_in) = (Some("abc".into()), vec!["s2".into()]);
                assert!(keep(c, std::slice::from_ref(&work), &none, now)?);
                assert_eq!(last_out(c, "s1")?, None, "it waits for the person");
                assert!(keep(c, &[work], &live_with("abc"), now)?);
                // The worker has another one in hand since, and something else is live.
                keep(c, &[told("h2", "s3", "working")], &live_with("def"), now + 1)?;
                let out = json!({ "deployment_id": "d43", "number": 43, "environment_id": ENV, "fix": false });
                for id in ["s1", "s2"] {
                    assert_eq!(last_out(c, id)?.unwrap().1, out, "{id}");
                }
                assert_eq!(last_out(c, "s3")?, None);
                keep(c, &[told("h3", "s2", "working")], &live_with("def"), now + 2)?;
                assert_eq!(last_out(c, "s2")?, None, "it is at another one");
                Ok(())
            })
            .unwrap();
        // A page of the console knows the conversation by its session.
        store
            .with_tx(|c| {
                c.execute(
                    "UPDATE activities SET external_id = 'session-3' WHERE id = 's3'",
                    [],
                )
            })
            .unwrap();
        for id in ["s3", "session-3"] {
            let got = crate::queries::get(&store, id, None).unwrap().unwrap();
            assert_eq!(got["activity"]["id"], "s3");
        }
    }

    /// D-120: a browser reads for whom each one waits and in which place, and the risk as the other's; the
    /// errors of two workers are two fixes of the same conversation.
    #[test]
    fn a_fix_that_waits_says_for_whom_until_it_begins_or_leaves() {
        store()
            .with_tx(|c| {
                agent(c, "s1", "p1");
                let (now, none) = (now_ms(), BTreeMap::new());
                let waits = |position: u32, asks: bool, risk: Option<&str>| WaitsFor {
                    handoff_id: "h1".into(),
                    position,
                    asks,
                    risk: risk.map(str::to_owned),
                    draft: false,
                    deployment_number: None,
                };
                let errors = |handoff: &str, worker: &str, position: u32| Told {
                    deployment_id: None,
                    about: "errors".into(),
                    worker: Some(worker.into()),
                    waits_for: Some(waits(position, true, Some("prompt_injection"))),
                    ..told(handoff, "s1", "starting")
                };
                let mut first = told("h1", "s1", "asking");
                first.risk = Some("prompt_injection".into());
                let queue = [first, errors("h2", "api", 1), errors("h3", "web", 2)];
                assert!(keep(c, &queue, &none, now)?);
                assert!(!keep(c, &queue, &none, now)?);
                let of = |c: &Connection, handoff: &str| {
                    let said = all(c)["s1"].clone();
                    let all = said.as_array().unwrap();
                    all.iter().find(|f| f["handoff_id"] == handoff).cloned()
                };
                assert_eq!(
                    of(c, "h2").unwrap(),
                    json!({
                        "handoff_id": "h2", "environment_id": ENV, "deployment_id": null, "incident_id": null,
                        "about": "errors", "worker": "api", "state": "starting", "why": null, "files": 0,
                        "checked_at": null, "pull_url": null, "risk": null,
                        "waits_for": { "handoff_id": "h1", "position": 1, "asks": true, "risk": "prompt_injection" },
                    })
                );
                assert_eq!(of(c, "h3").unwrap()["waits_for"]["position"], 2);
                // A risk without words here is only a question.
                let odd = Told {
                    waits_for: Some(waits(1, true, Some("rm -rf"))),
                    ..errors("h2", "api", 1)
                };
                keep(c, &[queue[0].clone(), odd, queue[2].clone()], &none, now)?;
                assert_eq!(
                    of(c, "h2").unwrap()["waits_for"],
                    json!({ "handoff_id": "h1", "position": 1, "asks": true, "risk": null })
                );
                // The agent is a message that the person did not send yet, in a chat nobody knows.
                let mut draft = Told {
                    waits_for: Some(WaitsFor {
                        draft: true,
                        ..waits(1, false, None)
                    }),
                    ..errors("h2", "api", 1)
                };
                draft.session_id = String::new();
                keep(c, &[draft, queue[2].clone()], &none, now)?;
                assert_eq!(
                    of(c, "h2").unwrap()["waits_for"],
                    json!({ "handoff_id": "h1", "position": 1, "asks": false, "risk": null, "draft": true })
                );

                // It can't begin yet, on its turn; then a worker that says nothing of it any more.
                let turn = Told {
                    waits_for: None,
                    why: Some("not_connected".into()),
                    state: "failed".into(),
                    ..errors("h2", "api", 1)
                };
                keep(c, &[turn, queue[2].clone()], &none, now + 1)?;
                let second = of(c, "h2").unwrap();
                assert_eq!(
                    (&second["why"], second.get("waits_for")),
                    (&json!("signed_out"), None)
                );
                keep(c, &[], &none, now + 1)?;
                let gone = of(c, "h3").unwrap();
                assert_eq!(
                    (&gone["state"], gone.get("waits_for")),
                    (&json!("stopped"), None)
                );
                Ok(())
            })
            .unwrap();
    }

    /// Behind a message that nobody sent there is no conversation yet. The fix is told all the same,
    /// of a shared project only, and goes to its own conversation when it begins.
    #[test]
    fn a_fix_nobody_saw_before_is_told_behind_an_unsent_message() {
        store()
            .with_tx(|c| {
                let now = now_ms();
                let mut seen = live_with("other");
                let waits = Told {
                    waits_for: Some(WaitsFor {
                        handoff_id: "h0".into(),
                        position: 1,
                        draft: true,
                        ..WaitsFor::default()
                    }),
                    ..told("h1", "", "starting")
                };
                let queue = std::slice::from_ref(&waits);
                // Nobody knows whose it is, or it could be of two projects.
                assert!(!keep(c, queue, &BTreeMap::new(), now)?);
                let status = seen["p1"].clone();
                seen.insert("p2".into(), status.clone());
                assert!(!keep(c, queue, &seen, now)?);
                seen.remove("p2");

                assert!(keep(c, queue, &seen, now)?);
                assert!(!keep(c, queue, &seen, now)?, "told once");
                let said = all(c);
                let entry = &said["fix:h1"][0];
                assert_eq!(entry["waits_for"]["draft"], true, "{said}");
                assert_eq!(entry["deployment_id"], D41);
                assert_eq!(entry.get("project"), None, "it stays here");

                // The person sent the message, and that agent ended: the fix has its chat.
                agent(c, "s1", "p1");
                assert!(keep(c, &[told("h1", "s1", "working")], &seen, now)?);
                let said = all(c);
                assert_eq!(said.as_object().unwrap().len(), 1, "{said}");
                assert_eq!(said["s1"][0]["state"], "working");
                assert_eq!(open_rows(c)?[0].last.project, None);

                // Of a project that is not shared, nothing is told.
                let hidden = BTreeMap::from([("p2".to_owned(), status)]);
                assert!(keep(
                    c,
                    &[Told {
                        handoff_id: "h2".into(),
                        ..waits
                    }],
                    &hidden,
                    now
                )?);
                assert_eq!(all(c).get("fix:h2"), None);
                Ok(())
            })
            .unwrap();
    }

    /// D-120: a browser that does not list a deployment still says it by its number, and a worker that
    /// stops saying it takes nothing back.
    #[test]
    fn a_fix_says_the_number_of_its_deployment_and_of_the_one_ahead() {
        store()
            .with_tx(|c| {
                agent(c, "s1", "p1");
                let (now, none) = (now_ms(), BTreeMap::new());
                let second = Told {
                    deployment_number: Some(42),
                    waits_for: Some(WaitsFor {
                        handoff_id: "h1".into(),
                        position: 1,
                        deployment_number: Some(41),
                        ..WaitsFor::default()
                    }),
                    ..told("h2", "s1", "starting")
                };
                assert!(keep(c, std::slice::from_ref(&second), &none, now)?);
                let said = all(c)["s1"][0].clone();
                assert_eq!(
                    (
                        &said["deployment_number"],
                        &said["waits_for"]["deployment_number"]
                    ),
                    (&json!(42), &json!(41))
                );
                let without = Told {
                    deployment_number: None,
                    ..second
                };
                keep(c, &[without], &none, now)?;
                assert_eq!(all(c)["s1"][0]["deployment_number"], 42);
                // A worker of an earlier version never says it: the field is not there at all.
                agent(c, "s2", "p1");
                keep(c, &[told("h3", "s2", "fixing")], &none, now)?;
                assert_eq!(all(c)["s2"][0].get("deployment_number"), None);
                Ok(())
            })
            .unwrap();
    }

    #[test]
    fn a_ready_fix_says_what_it_changed_and_the_disk_does_not() {
        let dir = tempfile::tempdir().unwrap();
        let store = crate::store::Store::open(dir.path()).unwrap();
        let file = |name: &str| json!({ "file": name, "added": 4, "removed": 1 });
        let changes = |what: &str| {
            json!([
                { "what": what, "files": [file("src/server.ts")],
                  "tested": "seen", "with": "pnpm test", "at": 7 },
                { "what": "Adds it", "files": [{ "file": "a.png", "is": "new" }], "tested": "no" },
                { "files": [file("package.json")] },
                { "yours": true, "files": [file("frete.py")] },
            ])
        };
        // As the worker says it; and with a word of a later version of it.
        let ready = |handoff: &str, about: &str, changes: Value| -> Told {
            serde_json::from_value(json!({
                "handoff_id": handoff, "session_id": "s1", "environment_id": ENV, "about": about,
                "deployment_id": about, "state": "ready", "commit": handoff, "changes": changes, "more_files": 2,
            }))
            .unwrap()
        };
        store
            .with_tx(|c| {
                agent(c, "s1", "p1");
                let (now, none) = (now_ms(), BTreeMap::new());
                let first = ready("h1", "d41", changes("Reads the `port` **sesame**"));
                assert!(keep(c, std::slice::from_ref(&first), &none, now)?);
                assert!(!keep(c, std::slice::from_ref(&first), &none, now)?);
                let said = all(c)["s1"][0].clone();
                assert_eq!(
                    (&said["changes"], &said["more_files"]),
                    (&changes("Reads the port sesame"), &json!(2))
                );
                // In one line, where its agent's last sentence would be.
                assert_eq!(said["line"], "Reads the port sesame, and 1 more change");
                // With the chat off, the agent's words stay here and all the rest goes.
                let mut quiet = said;
                quiet.as_object_mut().unwrap().remove("line");
                for change in quiet["changes"].as_array_mut().unwrap() {
                    change.as_object_mut().unwrap().remove("what");
                }
                assert_eq!(all_with(c, false)["s1"][0], quiet);
                // Only what it says of its changes is new.
                let mut later = changes("Reads it");
                later[1]["tested"] = json!("proven");
                let later = ready("h1", "d41", later);
                assert!(keep(c, std::slice::from_ref(&later), &none, now)?);
                let said = all(c)["s1"][0]["changes"].clone();
                assert_eq!(said[0]["what"], "Reads it");
                assert_eq!(said[1].get("tested"), None);
                // It works again: what it was is not what it will be. A worker that does not say it is
                // the same.
                assert!(keep(c, &[told("h1", "s1", "working")], &none, now)?);
                let quiet = all(c)["s1"][0].clone();
                assert_eq!(
                    (quiet.get("changes"), quiet.get("more_files")),
                    (None, None)
                );

                // With too much to say in one conversation, the earlier ones say nothing of it, and are
                // there.
                let long = |name: &str| {
                    let files: Vec<Value> = (0..60)
                        .map(|at| file(&format!("{name}/{}{at}", "x".repeat(400))))
                        .collect();
                    json!([{ "files": files }])
                };
                keep(
                    c,
                    &[ready("h1", "d41", long("a")), ready("h2", "d42", long("b"))],
                    &none,
                    now,
                )?;
                let said = all(c)["s1"].clone();
                let of = |at: usize| said[at].get("changes").is_some();
                assert_eq!(
                    (said.as_array().unwrap().len(), of(0), of(1)),
                    (2, true, false)
                );
                assert!(said.to_string().len() < 60 * 1024);
                keep(c, &[first], &none, now)?;
                Ok(())
            })
            .unwrap();
        for entry in std::fs::read_dir(dir.path()).unwrap() {
            let bytes = std::fs::read(entry.unwrap().path()).unwrap();
            let there = |text: &str| bytes.windows(text.len()).any(|w| w == text.as_bytes());
            assert!(!there("sesame") && !there("pnpm test"));
        }
    }

    /// D-161: the browser says which fix solves this one too, also once the worker has another in hand.
    #[test]
    fn a_fix_that_another_one_has_says_which() {
        store()
            .with_tx(|c| {
                agent(c, "s1", "p1");
                let (now, none) = (now_ms(), BTreeMap::new());
                let by = json!({ "handoff_id": "h1", "about": "d41" });
                let one = Told {
                    deployment_id: Some("d42".into()),
                    about: "d42".into(),
                    why: Some("already_fixed".into()),
                    fixed_by: serde_json::from_value(by.clone()).unwrap(),
                    ..told("h2", "s1", "failed")
                };
                keep(c, &[one], &none, now)?;
                keep(c, &[], &none, now + 1)?;
                let said = all(c)["s1"][0].clone();
                assert_eq!(
                    (&said["state"], &said["why"], &said["fixed_by"]),
                    (&json!("failed"), &json!("already_fixed"), &by)
                );
                Ok(())
            })
            .unwrap();
    }

    /// D-301: the conversation where the person asked for a work that goes on in another has it too, also once it is
    /// live. A session that is not known, or that their browser does not open, is not told.
    #[test]
    fn a_work_says_in_which_other_conversations_it_was_asked_for() {
        store()
            .with_tx(|c| {
                for (session, project) in [("s1", "p1"), ("talk", "p1"), ("private", "p2")] {
                    agent(c, session, project);
                }
                for (session, by) in [("company", "cloud"), ("console", "machine")] {
                    agent(c, session, "none");
                    c.execute(
                        "UPDATE activities SET project_id = NULL WHERE id = ?1",
                        [session],
                    )?;
                    c.execute(
                        "INSERT INTO chat_scopes (activity_id, scope, created_by, created_at)
                         VALUES (?1, 'company', ?2, 1)",
                        [session, by],
                    )?;
                }
                let now = now_ms();
                let mut work = Told {
                    commit: Some("a".into()),
                    ..told("h1", "s1", "ready")
                };
                keep(c, std::slice::from_ref(&work), &BTreeMap::new(), now)?;
                // As an older worker, or when they asked for it where it goes on.
                assert_eq!(all(c)["s1"][0].get("asked_in"), None);

                let sessions = ["company", "console", "nobody", "private", "s1", "talk"];
                work.asked_in = sessions.map(str::to_owned).to_vec();
                assert!(keep(c, std::slice::from_ref(&work), &BTreeMap::new(), now)?);
                let asked = json!(["company", "talk"]);
                assert_eq!(all(c)["s1"][0]["asked_in"], asked);
                keep(c, &[], &live_with("a"), now + 1)?;
                let live = all(c)["s1"][0].clone();
                assert_eq!(
                    (&live["deploy"]["state"], &live["asked_in"]),
                    (&json!("sent"), &asked)
                );
                Ok(())
            })
            .unwrap();
    }

    /// D-120: the ready one stays as it was while the next one works, then says with which it goes.
    #[test]
    fn a_ready_fix_says_what_goes_with_it() {
        store()
            .with_tx(|c| {
                agent(c, "s1", "p1");
                let (now, none) = (now_ms(), BTreeMap::new());
                let of = |handoff: &str, about: &str, state: &str, commit: &str| Told {
                    deployment_id: Some(about.into()),
                    about: about.into(),
                    commit: Some(commit.into()),
                    ..told(handoff, "s1", state)
                };
                let said = |c: &Connection, handoff: &str| {
                    let all = all(c)["s1"].clone();
                    let mut all = all.as_array().unwrap().iter();
                    all.find(|f| f["handoff_id"] == handoff).unwrap().clone()
                };
                let (first, next) = (
                    of("h1", "d41", "ready", "a"),
                    of("h2", "d42", "working", ""),
                );
                keep(c, &[first.clone(), next.clone()], &none, now)?;
                assert_eq!(said(c, "h1")["state"], "ready");
                let quiet = said(c, "h2");
                assert_eq!((quiet.get("goes_with"), quiet.get("carries")), (None, None));

                let along = Told {
                    why: Some("replaced".into()),
                    goes_with: Some("h2".into()),
                    commit: None,
                    ..of("h1", "d41", "stopped", "")
                };
                let both = Told {
                    carries: vec!["h1".into()],
                    ..of("h2", "d42", "ready", "b")
                };
                keep(c, &[along.clone(), both.clone()], &none, now)?;
                let one = said(c, "h1");
                assert_eq!(
                    (
                        &one["state"],
                        &one["why"],
                        &one["goes_with"],
                        one.get("carries")
                    ),
                    (&json!("stopped"), &json!("replaced"), &json!("h2"), None)
                );
                assert_eq!(said(c, "h2")["carries"], json!(["h1"]));

                // The next one works again: each is as it was, and the earlier one goes up by itself.
                keep(c, &[first.clone(), next], &none, now)?;
                let one = said(c, "h1");
                assert_eq!(
                    (&one["state"], one.get("goes_with")),
                    (&json!("ready"), None)
                );
                let mut live = live_with("a");
                keep(c, &[first, of("h2", "d42", "working", "")], &live, now)?;
                assert_eq!(said(c, "h1")["deploy"]["state"], "sent");
                // Merged on GitHub, which the worker did not hear of: it does not go up twice.
                keep(c, &[along, both], &live, now)?;
                assert_eq!(said(c, "h2").get("carries"), None);
                live.clear();
                keep(c, &[], &live, now + 1)?;
                assert_eq!(said(c, "h2")["state"], "stopped");
                Ok(())
            })
            .unwrap();
    }

    #[test]
    fn the_list_of_a_conversation_is_cut_and_its_queue_never_is() {
        store()
            .with_tx(|c| {
                agent(c, "s1", "p1");
                let now = now_ms();
                let fix = |n: usize, waits: bool| Told {
                    deployment_id: None,
                    incident_id: Some(format!("i{n}")),
                    about: format!("i{n}"),
                    waits_for: waits.then(|| WaitsFor {
                        handoff_id: "h0".into(),
                        position: n as u32,
                        ..WaitsFor::default()
                    }),
                    ..told(&format!("h{n}"), "s1", "starting")
                };
                let old: Vec<Told> = (100..115).map(|n| fix(n, false)).collect();
                let queue: Vec<Told> = (1..=15).map(|n| fix(n, true)).collect();
                keep(c, &[queue, old].concat(), &BTreeMap::new(), now)?;
                let said = all(c)["s1"].clone();
                let (waiting, others): (Vec<_>, Vec<_>) = said
                    .as_array()
                    .unwrap()
                    .iter()
                    .partition(|f| f.get("waits_for").is_some());
                assert_eq!((waiting.len(), others.len()), (15, TOLD_MAX));
                Ok(())
            })
            .unwrap();
    }

    /// D-92: after another check the fix still said why the one before was refused.
    #[test]
    fn a_refusal_ends_with_the_check_it_was_for() {
        store()
            .with_tx(|c| {
                agent(c, "s1", "p1");
                let (now, none) = (now_ms(), BTreeMap::new());
                let ready = |checked: &str, commit: &str| Told {
                    checked_at: Some(checked.into()),
                    commit: Some(commit.into()),
                    cause: Some("not_found".into()),
                    ..told("h1", "s1", "ready")
                };
                let refuse = |c: &Connection| -> rusqlite::Result<()> {
                    let row = open_rows(c)?.remove(0);
                    let deploy = Some(Deploy {
                        state: "refused".into(),
                        why: Some("main_moved".into()),
                        ..Deploy::default()
                    });
                    let last = Last {
                        deploy,
                        ..row.last.clone()
                    };
                    set_last(c, &row, &last, None)
                };
                let refused = |c: &Connection| all(c)["s1"][0].get("deploy").is_some();
                keep(c, &[ready("9:41", "a")], &none, now)?;
                assert_eq!(open_rows(c)?[0].last.cause.as_deref(), Some("not_found"));
                refuse(c)?;
                assert!(!keep(c, &[ready("9:41", "a")], &none, now)?);
                assert!(refused(c), "the same check");
                // The same commit with another check, another commit, and the agent at work on it.
                for next in [
                    ready("9:50", "a"),
                    ready("9:50", "b"),
                    told("h1", "s1", "working"),
                ] {
                    refuse(c)?;
                    assert!(keep(c, std::slice::from_ref(&next), &none, now)?);
                    assert!(!refused(c), "{next:?}");
                }
                Ok(())
            })
            .unwrap();
    }

    #[test]
    fn a_deploy_nobody_answered_for_can_be_asked_for_again() {
        store()
            .with_tx(|c| {
                agent(c, "s1", "p1");
                let now = now_ms();
                let ready = told("h1", "s1", "ready");
                keep(c, std::slice::from_ref(&ready), &BTreeMap::new(), now)?;
                let row = open_rows(c)?.remove(0);
                let last = Last {
                    deploy: Some(Deploy {
                        state: "sending".into(),
                        at: Some(now),
                        ..Deploy::default()
                    }),
                    ..row.last.clone()
                };
                set_last(c, &row, &last, None)?;
                assert!(!keep(c, std::slice::from_ref(&ready), &BTreeMap::new(), now + 1)?);
                let shown = all(c)["s1"][0]["deploy"].clone();
                assert_eq!(shown["state"], "sending");
                assert!(shown.get("at").is_none(), "{shown}");
                let later = now + DEPLOY_TIMEOUT_MS as i64 + 120_000;
                assert!(keep(c, std::slice::from_ref(&ready), &BTreeMap::new(), later)?);
                assert_eq!(
                    all(c)["s1"][0]["deploy"],
                    json!({ "state": "refused", "deployment_id": null, "number": null, "why": "no_answer" })
                );
                Ok(())
            })
            .unwrap();
    }

    /// What the worker says of a fix is what the browser opens; and a fix may say nothing of it.
    #[test]
    fn a_fix_says_what_it_changed_as_the_fixture_does() {
        let fixture: Value =
            serde_json::from_str(include_str!("../../tests/fixtures/names-v1-details.json"))
                .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let store = crate::store::Store::open(dir.path()).unwrap();
        store
            .with_tx(|c| {
                agent(c, "s1", "p1");
                for (_, fixes) in fixture["joined"]["fixes"].as_object().unwrap() {
                    for fix in fixes.as_array().unwrap() {
                        let mut told = fix.clone();
                        told["session_id"] = json!("s1");
                        let told: Told = serde_json::from_value(told).unwrap();
                        keep(c, &[told], &BTreeMap::new(), now_ms())?;
                        let said = all(c)["s1"].clone();
                        let said = said.as_array().unwrap().iter();
                        let mut said = said.filter(|f| f["handoff_id"] == fix["handoff_id"]);
                        let said = said.next().unwrap();
                        for field in ["changes", "after_message", "taken_out"] {
                            assert_eq!(said.get(field), fix.get(field), "{field}");
                        }
                    }
                }
                Ok(())
            })
            .unwrap();
    }

    /// D-363: iii cloud is told that the agent is on the person's message for as long as it is, with what was ready.
    #[test]
    fn iii_cloud_is_told_that_the_agent_is_on_the_person_s_message_until_it_ends() {
        let dir = tempfile::tempdir().unwrap();
        let store = crate::store::Store::open(dir.path()).unwrap();
        let said = |c: &Connection, state: &str, on_message: bool| {
            let told: Told = serde_json::from_value(json!({
                "handoff_id": "h1", "session_id": "s1", "environment_id": "e1", "deployment_id": "d1",
                "about": "d1", "state": state, "on_message": on_message, "files": 1, "checked_at": "now",
                "changes": [{ "what": "Reads the port", "files": [{ "file": "a" }] }],
            }))
            .unwrap();
            keep(c, &[told], &BTreeMap::new(), now_ms()).unwrap();
            all(c)["s1"][0].clone()
        };
        store
            .with_tx(|c| {
                agent(c, "s1", "p1");
                assert!(said(c, "ready", false).get("on_message").is_none());
                let on_it = said(c, "working", true);
                assert_eq!(on_it["on_message"], true, "{on_it}");
                assert_eq!(on_it["changes"][0]["what"], "Reads the port", "{on_it}");
                assert!(said(c, "ready", false).get("on_message").is_none());
                Ok(())
            })
            .unwrap();
    }

    /// D-331: what came back after a message says what changed first, and its line is still of the main change.
    #[test]
    fn what_came_back_after_a_message_is_told_as_far_as_there_is_room() {
        let changed = |mut said: Value| -> Changed {
            let files = json!([{ "file": "a" }]);
            for list in ["changes", "taken_out"] {
                for change in said
                    .get_mut(list)
                    .and_then(Value::as_array_mut)
                    .into_iter()
                    .flatten()
                {
                    change["files"] = files.clone();
                }
            }
            serde_json::from_value::<Changed>(said).unwrap().known()
        };
        let back = changed(json!({
            "after_message": "changed",
            "changes": [
                { "what": "Adds a test", "after_message": true },
                { "what": "Charges by weight.", "main": true },
                { "what": "Adds /health" },
            ],
            "taken_out": [{ "what": "Names the region" }],
        }));
        let line = Some("Charges by weight, and 2 more changes");
        assert_eq!(back.in_a_line().as_deref(), line);
        let whole = json!(back).to_string().len();
        assert_eq!(back.clone().within(whole), back);
        // With less room, what was taken out goes first.
        let less = back.clone().within(whole - 1);
        assert_eq!(less.changes, back.changes);
        assert_eq!(
            (less.after_message.as_deref(), less.taken_out.len()),
            (Some("changed"), 0)
        );
        assert_eq!(less.within(10), Changed::default());
        // With the chat off, none of the agent's words go.
        let mut quiet = back;
        quiet.unsaid();
        let words = ["Adds", "Charges", "Names"];
        let said = json!(quiet).to_string();
        assert!(!words.iter().any(|word| said.contains(word)), "{said}");
        assert_eq!(quiet.taken_out.len(), 1);

        // A worker of before says nothing of it, and a word this version does not know is not told.
        let before = json!({ "changes": [{ "what": "Adds a test" }, { "what": "Adds /health" }] });
        let old = changed(before.clone());
        assert_eq!(
            old.in_a_line().as_deref(),
            Some("Adds a test, and 1 more change")
        );
        assert!(!json!(old).to_string().contains("after_message"));
        let mut newer = before;
        newer["after_message"] = json!("better");
        assert_eq!(changed(newer).after_message, None);
    }

    #[test]
    fn a_fix_has_the_fields_of_the_fixture() {
        let fixture: Value =
            serde_json::from_str(include_str!("../../tests/fixtures/names-v1-places.json"))
                .unwrap();
        let fields = |entry: &Value| {
            let mut keys: Vec<String> = entry
                .as_object()
                .unwrap()
                .iter()
                .map(|(k, _)| k.clone())
                .collect();
            keys.sort();
            keys
        };
        let deploy = Deploy {
            at: Some(1),
            ..Deploy::default()
        };
        for entry in fixture["joined"]["fixes"]
            .as_object()
            .unwrap()
            .values()
            .flat_map(|f| f.as_array().unwrap())
        {
            let said = json!(Entry {
                line: None,
                environment_id: ENV.into(),
                deployment_id: None,
                deployment_number: None,
                incident_id: None,
                handoff_id: "h1".into(),
                work_id: None,
                about: entry["about"].as_str().map(str::to_owned),
                worker: None,
                waits_for: None,
                goes_with: None,
                fixed_by: None,
                carries: vec![],
                commits: None,
                leaves_out: None,
                asked_in: vec![],
                changed: Changed::default(),
                state: "ready".into(),
                why: None,
                files: 0,
                checked_at: None,
                pull_url: None,
                on_message: false,
                review: false,
                risk: None,
                deploy: entry.get("deploy").map(|_| Deploy {
                    at: None,
                    ..deploy.clone()
                }),
            });
            // It came after the fixture, which the web has too: a page that does not know it ignores it.
            let mut keys = fields(&said);
            keys.retain(|k| k != "handoff_id");
            assert_eq!(keys, fields(entry));
            if entry.get("deploy").is_some() {
                assert_eq!(fields(&said["deploy"]), fields(&entry["deploy"]));
            }
            assert!(STATES.contains(&entry["state"].as_str().unwrap()));
        }
    }
}
