//! What iii cloud runs of this machine's projects (§6.1). The `iii-cloud` worker reads iii cloud
//! and the folders' git (`iii-cloud::project::status`); this module asks it, and keeps the last
//! answer in memory only. The view takes the ids of the projects from it, in the clear; the
//! branch, the commits and who made them go only sealed, with the names of the work.
//!
//! [`super::view`] reads the memory and never asks: the worker calls it, and asking the worker
//! from there would go round. Without the worker, or with one that lacks the function, nothing is
//! kept and nothing else changes.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use iii_activity::now_ms;
use iii_sdk::{CallRequest, Capture, Error, IIIClient, ObserverHandle, Source};
use rusqlite::{Connection, params};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::Notify;
use tokio::task::JoinSet;

use super::{SharedProject, fixes, remote};
use crate::ctx::Ctx;
use crate::store::Store;

const STATUS_FN: &str = "iii-cloud::project::status";
/// What the worker says when something of iii cloud changed.
pub const EVENT: &str = "iii-cloud::on-change";
const TURN: &str = "harness::on-turn-completed";
/// Where both arrive.
pub const CHANGED_FN: &str = "control-plane::cloud-changed";
/// What the person said about the links, by project of this machine.
const LINKS: &str = "cloud_links";

/// How often it is read while the machine shares or the page is open.
const EVERY: Duration = Duration::from_secs(60);
/// The least time between two reads, however much changes.
const APART: Duration = Duration::from_secs(3);
const TIMEOUT_MS: u64 = 25_000;
/// The same for a link the person waits for: what brings it from iii cloud waits 10 s.
const LINK_TIMEOUT_MS: u64 = 8_000;
/// Projects asked for at the same time, and folders in one call.
const AT_ONCE: usize = 4;
const FOLDERS: usize = 20;
/// iii cloud projects of one project of the machine.
const PROJECTS_MAX: usize = 10;
/// Subjects of the commits that are not live, per environment, in the sealed set.
const FIRST: usize = 10;
/// How far back the sealed set says who made a commit.
const MADE_MS: i64 = 14 * 24 * 3_600_000;
/// A commit this old whose author is not known never will be.
const SETTLED_MS: i64 = 2 * 60_000;
/// How long the count of a folder holds while git does not count it again.
const COUNT_LASTS_MS: i64 = 10 * 60_000;

// --- what the worker answers ----------------------------------------------------------------

/// What `iii-cloud::project::status` says of one project's folders. What this control plane does
/// not know of a newer worker is ignored, and what an older one does not say is empty.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Status {
    /// `connected`, `signed_out`, `unreachable`, `error` (iii cloud answered with one) or `api_key`.
    pub account: String,
    /// When iii cloud last answered.
    pub read_at: Option<String>,
    pub folders: Vec<Folder>,
    /// Every fix the worker has in hand, whatever folders were asked for. `None`: a worker that
    /// does not fix.
    pub fixes: Option<Vec<fixes::Told>>,
    /// When the worker answered this.
    #[serde(skip)]
    pub asked_at: Option<CountedAt>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Folder {
    pub folder: String,
    pub root: Option<String>,
    pub repository: Option<String>,
    /// Why no project is linked, as the worker's code.
    pub why: Option<String>,
    pub checkout: Option<Checkout>,
    pub projects: Vec<Project>,
    pub commits: Vec<Born>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Checkout {
    pub branch: Option<String>,
    pub head: String,
    pub changed: u32,
    pub unpushed: u32,
    /// `None`: git did not count them, or the worker is of before it said so.
    pub counted_at: Option<CountedAt>,
}

/// When git counted a folder, or the worker answered, in ms. The hour alone is no change: a folder is counted every
/// minute, and the names are not sealed again for a count that says the same.
#[derive(Debug, Clone, Copy, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CountedAt(i64);

impl CountedAt {
    /// As the other moments of an answer are said.
    pub(crate) fn says(self) -> Option<String> {
        let at = chrono::DateTime::from_timestamp_millis(self.0)?;
        Some(at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
    }
}

impl PartialEq for CountedAt {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Project {
    pub id: String,
    pub name: String,
    pub team_slug: String,
    pub slug: String,
    pub how: String,
    pub environments: Vec<Environment>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Environment {
    pub id: String,
    pub name: String,
    pub production: bool,
    pub branch: Option<String>,
    pub url: Option<String>,
    pub status: String,
    pub health: Option<String>,
    pub needs: Vec<Need>,
    pub current: Option<Live>,
    pub latest: Option<Newest>,
    pub not_live: Option<NotLive>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Need {
    pub kind: String,
    pub count: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Live {
    pub id: String,
    pub number: u32,
    /// It brought no new code. A worker from before this field says nothing: `false`.
    pub rollback: bool,
    pub sha: Option<String>,
    pub finished_at: Option<String>,
    /// The head of the pull request that brought `sha`, when GitHub made that commit.
    pub pull_head: Option<String>,
    pub commits: Vec<Commit>,
    /// Which of the commits made here it runs. `None`: not known.
    pub made: Option<MadeHere>,
}

/// The commits made on this machine against production; one in neither list says nothing.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct MadeHere {
    pub live: Vec<String>,
    pub not_live: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Newest {
    pub id: String,
    pub number: u32,
    pub status: String,
    pub stage: Option<String>,
    pub sha: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct NotLive {
    pub served: String,
    pub count: u32,
    pub on_github: u32,
    pub commits: Vec<Commit>,
    /// The words of the person's that publish them, as the `iii-cloud` worker reads them.
    pub to_publish_they_write: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Commit {
    pub sha: String,
    pub message: String,
}

/// A commit made on this machine: when, and the key of the folder it was made in.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Born {
    pub sha: String,
    pub at: i64,
    pub folder_key: String,
}

// --- the memory -------------------------------------------------------------------------------

/// The last answer for each project of the machine. `None` while the worker did not answer yet,
/// and without one that has the function.
#[derive(Default)]
pub struct State {
    seen: Mutex<Option<BTreeMap<String, Status>>>,
    kick: Notify,
    read: Mutex<Option<Instant>>,
    /// Commits looked at that have no author known.
    settled: Mutex<HashSet<String>>,
    /// The worker that answered can fix what iii cloud runs (§6.2).
    can_fix: Mutex<bool>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl State {
    /// Something in iii cloud, in a folder or in the links may have changed.
    pub fn kick(&self) {
        self.kick.notify_one();
    }

    pub fn can_fix(&self) -> bool {
        *lock(&self.can_fix)
    }
}

/// What is known of a project of this machine, with what the person took out of its links left
/// out. `None`: there is no `iii-cloud` worker that knows, or it was not asked yet. It reads the
/// store: never call it from inside `with_conn`.
pub fn of(ctx: &Ctx, project: &str) -> Option<Status> {
    let state = &ctx.federation.cloud;
    // Whoever looks while nobody else did, as a page just opened, brings the next read closer.
    if lock(&state.read).is_none_or(|at| at.elapsed() > EVERY) {
        state.kick();
    }
    let mut status = lock(&state.seen).as_ref()?.get(project).cloned()?;
    let removed = links(&ctx.store).remove(project).unwrap_or_default().remove;
    for folder in &mut status.folders {
        folder.projects.retain(|p| !removed.contains(&p.id));
    }
    Some(status)
}

/// The iii cloud projects of a project of the machine, the ones the person chose first.
fn ids(status: &Status) -> Vec<String> {
    let mut ids: Vec<String> = vec![];
    for project in status.folders.iter().flat_map(|f| &f.projects) {
        if ids.len() < PROJECTS_MAX && !ids.contains(&project.id) {
            ids.push(project.id.clone());
        }
    }
    ids
}

/// The folder to work in for one iii cloud project of a project of this machine: the one whose
/// repository it is, before one the person only chose it for. `None`: it is not linked.
pub(super) fn folder_of(ctx: &Ctx, project: &str, cloud: &str) -> Option<String> {
    let status = of(ctx, project)?;
    status
        .folders
        .iter()
        .filter_map(|f| Some((f, f.projects.iter().find(|p| p.id == cloud)?)))
        .min_by_key(|(_, p)| p.how == "chosen")
        .map(|(f, _)| f.folder.clone())
}

/// The fixes the worker has in hand now, or the code of why it did not say.
pub(super) async fn fixes_now(ctx: &Ctx) -> Result<Vec<fixes::Told>, &'static str> {
    match ask(ctx, &[], &Links::default(), LINK_TIMEOUT_MS).await {
        Ok(status) => status.fixes.ok_or("worker_missing"),
        Err(Fail::Missing) => Err("worker_missing"),
        Err(Fail::Quiet) => Err("worker_silent"),
    }
}

/// Reads the fixes, and nothing else, for an answer that can't wait for the next [`run`].
pub(crate) async fn read_fixes(ctx: &Ctx) -> Result<(), &'static str> {
    let began = now_ms();
    let told = fixes_now(ctx).await?;
    let seen = lock(&ctx.federation.cloud.seen).clone().unwrap_or_default();
    ctx.store
        .with_tx(|conn| fixes::keep(conn, &told, &seen, began))
        .map_err(|_| "failed")?;
    Ok(())
}

/// What a set says of one repository of a project (§6.1.5). Never the path of a folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct Place {
    repository: Option<String>,
    why: Option<String>,
    cloud: Vec<String>,
    branch: Option<String>,
    head: Option<String>,
    changed: u32,
    unpushed: u32,
    /// Absent: nobody counted them now, and they say nothing.
    #[serde(skip_serializing_if = "Option::is_none")]
    counted_at: Option<CountedAt>,
    not_live: BTreeMap<String, Behind>,
}

/// What the folders of one repository add up to.
struct Sum {
    place: Place,
    /// The top of each folder in it: two of them in the same one are one.
    roots: Vec<Option<String>>,
    /// The environments that some folder of it was not compared with, and should have been.
    unknown: BTreeSet<String>,
}

impl Sum {
    fn add(&mut self, other: Sum) {
        let (place, theirs) = (&mut self.place, other.place);
        for id in theirs.cloud {
            if place.cloud.len() < PROJECTS_MAX && !place.cloud.contains(&id) {
                place.cloud.push(id);
            }
        }
        if other.roots.iter().all(|root| self.roots.contains(root)) {
            for (environment, behind) in theirs.not_live {
                place.not_live.entry(environment).or_insert(behind);
            }
            return;
        }
        self.roots.extend(other.roots);
        self.unknown.extend(other.unknown);
        place.changed += theirs.changed;
        // One that was not counted leaves the sum unknown, and the sum is as old as its oldest count.
        place.counted_at = place
            .counted_at
            .zip(theirs.counted_at)
            .map(|(one, other)| CountedAt(one.0.min(other.0)));
        // The commits are of the folder that has more of them, which says its branch too.
        let most = |of: &BTreeMap<String, Behind>| of.values().map(|b| b.count).max();
        if most(&theirs.not_live) > most(&place.not_live).or(Some(0)) {
            (place.branch, place.head) = (theirs.branch, theirs.head);
            place.unpushed = theirs.unpushed;
        }
        for (environment, behind) in theirs.not_live {
            let known = place.not_live.get(&environment);
            if known.is_none_or(|known| behind.count > known.count) {
                place.not_live.insert(environment, behind);
            }
        }
    }

    /// "None is missing" is of all its folders: with one that was not compared, it is not known.
    fn place(mut self) -> Place {
        let known = |environment: &String, behind: &mut Behind| {
            behind.count > 0 || !self.unknown.contains(environment)
        };
        self.place.not_live.retain(known);
        self.place
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct Behind {
    served: String,
    count: u32,
    on_github: u32,
    first: Vec<String>,
    /// The commit of each of `first`, for who made it (`made`).
    first_shas: Vec<String>,
}

fn places_of(status: &Status) -> Vec<Place> {
    let mut sums: Vec<Sum> = vec![];
    for folder in &status.folders {
        let checkout = folder.checkout.clone().unwrap_or_default();
        let mut cloud: Vec<String> = folder.projects.iter().map(|p| p.id.clone()).collect();
        cloud.truncate(PROJECTS_MAX);
        let not_live = folder
            .projects
            .iter()
            .flat_map(|p| &p.environments)
            .filter_map(|e| {
                let behind = e.not_live.as_ref()?;
                let (first_shas, first) = behind
                    .commits
                    .iter()
                    .filter_map(|c| Some((c.sha.clone(), super::names::clip(&c.message)?)))
                    .take(FIRST)
                    .unzip();
                Some((
                    e.id.clone(),
                    Behind {
                        served: behind.served.clone(),
                        count: behind.count,
                        on_github: behind.on_github,
                        first,
                        first_shas,
                    },
                ))
            })
            .collect();
        let place = Place {
            repository: folder.repository.clone(),
            why: folder.why.clone(),
            cloud,
            branch: checkout.branch,
            head: Some(checkout.head).filter(|head| !head.is_empty()),
            changed: checkout.changed,
            unpushed: checkout.unpushed,
            counted_at: checkout.counted_at,
            not_live,
        };
        // Production is compared from any branch, and another environment from its own.
        let environments = folder.projects.iter().flat_map(|p| &p.environments);
        let unknown = environments
            .filter(|e| e.current.is_some() && e.not_live.is_none())
            .filter(|e| e.production || (e.branch.is_some() && e.branch == place.branch))
            .map(|e| e.id.clone())
            .collect();
        let sum = Sum {
            place,
            roots: vec![folder.root.clone()],
            unknown,
        };
        // One for each repository, with what is in all its folders.
        let repository = &sum.place.repository;
        let same = sums
            .iter()
            .position(|s| repository.is_some() && s.place.repository == *repository);
        if let Some(first) = same.map(|at| &mut sums[at]) {
            first.add(sum);
        } else if !sums.iter().any(|s| s.place == sum.place) {
            sums.push(sum);
        }
    }
    sums.into_iter().map(Sum::place).collect()
}

/// What the view and the sealed set take from the memory, for the shared projects.
#[derive(Default)]
pub(super) struct Shown {
    /// By project: the ids that leave in the clear.
    pub ids: BTreeMap<String, Vec<String>>,
    /// By project: what leaves sealed.
    pub places: BTreeMap<String, Vec<Place>>,
}

pub(super) fn shown(ctx: &Ctx, projects: &BTreeMap<String, SharedProject>) -> Shown {
    let mut shown = Shown::default();
    for project in projects.keys() {
        if let Some(status) = of(ctx, project) {
            shown.ids.insert(project.clone(), ids(&status));
            shown.places.insert(project.clone(), places_of(&status));
        }
    }
    shown
}

// --- asking -------------------------------------------------------------------------------------

enum Fail {
    /// No worker, or one that does not have the function.
    Missing,
    /// It did not answer this time: what is known stays.
    Quiet,
}

async fn ask(
    ctx: &Ctx,
    folders: &[String],
    links: &Links,
    timeout_ms: u64,
) -> Result<Status, Fail> {
    let answer = ctx
        .iii
        .call(CallRequest {
            function_id: STATUS_FN.into(),
            payload: json!({
                "folders": folders, "chosen": links.add, "removed": links.remove,
            }),
            action: None,
            timeout_ms: Some(timeout_ms),
        })
        .await;
    match answer {
        Ok(status) => match serde_json::from_value::<Status>(status) {
            Ok(mut status) => {
                status.asked_at = Some(CountedAt(now_ms()));
                Ok(status)
            }
            Err(error) => {
                tracing::warn!(%error, "the iii-cloud worker's answer could not be read");
                Err(Fail::Quiet)
            }
        },
        Err(Error::Remote { code, .. }) if code == "function_not_found" => Err(Fail::Missing),
        Err(error) => {
            tracing::debug!(%error, "the iii-cloud worker did not say what runs in iii cloud");
            Err(Fail::Quiet)
        }
    }
}

/// A folder that is in no repository: how a project without a folder has the links the person
/// chose, and how an id is looked at before it is one.
const NOWHERE: &str = "/";

async fn ask_project(
    ctx: Arc<Ctx>,
    id: String,
    folders: Vec<String>,
    links: Links,
) -> (String, Result<Status, Fail>) {
    let folders = match folders.is_empty() {
        true if links.add.is_empty() => vec![],
        true => vec![NOWHERE.to_owned()],
        false => folders,
    };
    let mut all: Option<Status> = None;
    for few in folders.chunks(FOLDERS) {
        match ask(&ctx, few, &links, TIMEOUT_MS).await {
            Ok(status) => match &mut all {
                Some(all) => all.folders.extend(status.folders),
                None => all = Some(status),
            },
            Err(fail) => return (id, Err(fail)),
        }
    }
    (id, Ok(all.unwrap_or_default()))
}

/// Git did not answer in it: nothing is said of the folder.
fn is_unread(folder: &Folder) -> bool {
    folder.root.is_none() && folder.why.is_none()
}

/// What a read says, put beside what was known: a project that was not answered keeps it, and
/// so does a folder where git did not. A count is kept while the folder is on the same commit.
fn keep_known(fresh: &mut Status, known: Option<&Status>) {
    let Some(known) = known else { return };
    for folder in &mut fresh.folders {
        let Some(before) = known.folders.iter().find(|f| f.folder == folder.folder) else {
            continue;
        };
        if is_unread(folder) {
            *folder = before.clone();
            fresh.asked_at = known.asked_at;
        } else if let (Some(now), Some(before)) = (&mut folder.checkout, &before.checkout)
            && now.counted_at.is_none()
            && before.counted_at.is_some()
            && (&now.branch, &now.head) == (&before.branch, &before.head)
        {
            *now = before.clone();
        }
    }
}

/// A count that could not be made again for this long is not what the folder has now.
fn forget_old_counts(status: &mut Status, now: i64) {
    let checkouts = status
        .folders
        .iter_mut()
        .filter_map(|f| f.checkout.as_mut());
    for checkout in checkouts {
        let old = |at: &CountedAt| now - at.0 > COUNT_LASTS_MS;
        checkout.counted_at = checkout.counted_at.filter(|at| !old(at));
    }
}

/// Each project of the machine with its folders and what the person said of its links.
async fn to_ask(ctx: &Ctx) -> Vec<(String, Vec<String>, Links)> {
    let projects = super::project_list(ctx).await;
    let links = links(&ctx.store);
    projects
        .iter()
        .filter_map(|p| {
            let id = p["id"].as_str()?.to_owned();
            let folders = p["folders"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|f| f.as_str().map(str::to_owned))
                .collect();
            let of_it = links.get(&id).cloned().unwrap_or_default();
            Some((id, folders, of_it))
        })
        .collect()
}

/// These projects as they are now, for an answer to the person: they commit and ask at once, and the last [`read`] may
/// be of a minute ago (D-258). One that was not all read within `wait` is not there: [`of`] has what was known of it.
pub(crate) async fn read_again(
    ctx: &Arc<Ctx>,
    projects: &[String],
    wait: Duration,
) -> HashMap<String, Status> {
    let until = tokio::time::Instant::now() + wait;
    let mut asked = tokio::time::timeout_at(until, to_ask(ctx))
        .await
        .unwrap_or_default();
    asked.retain(|(id, ..)| projects.contains(id));
    let mut asking = JoinSet::new();
    for (id, folders, links) in asked {
        asking.spawn(ask_project(ctx.clone(), id, folders, links));
    }
    let mut fresh = HashMap::new();
    while let Ok(Some(one)) = tokio::time::timeout_at(until, asking.join_next()).await {
        if let Ok((id, Ok(mut status))) = one
            && !status.folders.iter().any(is_unread)
        {
            status.fixes = None;
            fresh.insert(id, status);
        }
    }
    // What the screens show is read again too.
    ctx.federation.cloud.kick();
    fresh
}

/// Reads every project of the machine. Gives whether what is known changed.
async fn read(ctx: &Arc<Ctx>) -> bool {
    let asked = to_ask(ctx).await;
    if ctx.projects_cache().is_none() {
        // The harness is not up: which projects there are is not known.
        return false;
    }
    let known = lock(&ctx.federation.cloud.seen).clone();
    let began = now_ms();
    let mut told: Option<Vec<fixes::Told>> = None;
    let mut answered = false;
    let mut fresh: BTreeMap<String, Status> = BTreeMap::new();
    for few in asked.chunks(AT_ONCE) {
        let asking: Vec<_> = few
            .iter()
            .cloned()
            .map(|(id, folders, links)| tokio::spawn(ask_project(ctx.clone(), id, folders, links)))
            .collect();
        for one in asking {
            let Ok((id, answer)) = one.await else {
                continue;
            };
            let before = known.as_ref().and_then(|k| k.get(&id));
            match answer {
                Ok(mut status) => {
                    answered = true;
                    // Every answer has them all: they are not of this project.
                    told = status.fixes.take().or(told);
                    keep_known(&mut status, before);
                    fresh.insert(id, status);
                }
                Err(Fail::Missing) => {
                    *lock(&ctx.federation.cloud.can_fix) = false;
                    return lock(&ctx.federation.cloud.seen).take().is_some();
                }
                Err(Fail::Quiet) => {
                    if let Some(before) = before {
                        fresh.insert(id, before.clone());
                    }
                }
            }
        }
    }
    fresh
        .values_mut()
        .for_each(|status| forget_old_counts(status, now_ms()));
    // One that did not answer this time can still fix.
    let turned = {
        let mut can_fix = lock(&ctx.federation.cloud.can_fix);
        answered && std::mem::replace(&mut *can_fix, told.is_some()) != told.is_some()
    };
    let moved = ctx
        .store
        .with_tx(|conn| {
            authors(ctx, conn, &fresh, now_ms())?;
            match &told {
                Some(told) => fixes::keep(conn, told, &fresh, began),
                None => Ok(false),
            }
        })
        .unwrap_or(false);
    // When it was read is not something that changed.
    let says = |seen: &BTreeMap<String, Status>| -> BTreeMap<String, Status> {
        let mut seen = seen.clone();
        seen.values_mut().for_each(|status| status.read_at = None);
        seen
    };
    let changed = moved || turned || known.as_ref().map(says) != Some(says(&fresh));
    *lock(&ctx.federation.cloud.seen) = Some(fresh);
    changed
}

/// Keeps the memory: at every end of a turn, when the worker says something changed, and every
/// minute while the machine shares or the page is open.
pub async fn run(ctx: Arc<Ctx>) {
    loop {
        let state = &ctx.federation.cloud;
        let told = tokio::time::timeout(EVERY, state.kick.notified())
            .await
            .is_ok();
        let shares = crate::config::current(&ctx.policy).federation.sharing;
        if !told && !shares && !ctx.iii.is_observed(crate::ingest::CHANGED) {
            continue;
        }
        let last = *lock(&state.read);
        if let Some(wait) = last.and_then(|at| APART.checked_sub(at.elapsed())) {
            tokio::time::sleep(wait).await;
        }
        *lock(&state.read) = Some(Instant::now());
        if read(&ctx).await {
            // The Console shows more of it than the view has.
            ctx.federation.announce_again();
        }
        // Always: what a fix waits for changes without a change in the link, and a draft may be gone.
        crate::attention::fixes(&ctx).await;
        crate::messages::brief::after_deploys(&ctx).await;
    }
}

/// The end of every turn of an agent: what it committed is read before its worktree goes.
pub fn observe(iii: &IIIClient) -> ObserverHandle {
    iii.observe(
        Source::function(TURN)
            .filters(json!({ "input.terminal": { "$eq": true } }))
            .capture([Capture::Output]),
        CHANGED_FN,
    )
}

/// Whether an event is worth a read: the worker also tells of checks, runs and secrets.
pub fn matters(event: &Value) -> bool {
    !matches!(
        event["output"]["kind"].as_str(),
        Some("check" | "run" | "secret" | "machine")
    )
}

// --- who made a commit -----------------------------------------------------------------------------

/// The session of the harness, with its folder, that may have made a commit.
struct Session {
    id: String,
    project: Option<String>,
    keys: Vec<String>,
}

fn sessions(conn: &Connection) -> rusqlite::Result<Vec<Session>> {
    // Only a session a person or a workflow started has its folder: a sub-agent is its root.
    let mut statement = conn.prepare(
        "SELECT id, project_id, json_extract(attributes, '$.workspace_key') AS folder,
                COALESCE(json_extract(attributes, '$.workspace_ancestors'), '')
         FROM activities WHERE kind = 'agent.session' AND folder IS NOT NULL",
    )?;
    statement
        .query_map([], |r| {
            let (folder, around): (String, String) = (r.get(2)?, r.get(3)?);
            Ok(Session {
                id: r.get(0)?,
                project: r.get(1)?,
                keys: std::iter::once(folder)
                    .chain(around.split(',').map(str::to_owned))
                    .filter(|key| !key.is_empty())
                    .collect(),
            })
        })?
        .collect()
}

/// Whether the session, or an agent under it, was at work in the second of `at`: git keeps a
/// commit's hour in seconds.
fn at_work(conn: &Connection, session: &str, at: i64) -> rusqlite::Result<bool> {
    conn.prepare_cached(
        "WITH RECURSIVE tree(id) AS (
             SELECT ?1 UNION
             SELECT a.id FROM activities a JOIN tree ON a.parent_id = tree.id
              WHERE a.kind = 'agent.session')
         SELECT EXISTS (SELECT 1 FROM tree WHERE
             (SELECT h.to_value FROM history h
               WHERE h.activity_id = tree.id AND h.type IN ('created','state') AND h.at <= ?2
               ORDER BY h.seq DESC LIMIT 1) IN ('starting','running','stopping')
             OR EXISTS (SELECT 1 FROM history h
               WHERE h.activity_id = tree.id AND h.type IN ('created','state')
                 AND h.at > ?2 AND h.at < ?2 + 1000
                 AND h.to_value IN ('starting','running','stopping')))",
    )?
    .query_row(params![session, at], |r| r.get(0))
}

fn author(conn: &Connection, sha: &str) -> rusqlite::Result<bool> {
    conn.prepare_cached("SELECT 1 FROM commit_made WHERE sha = ?1")?
        .exists([sha])
}

/// Writes who made each commit that has one author only: the one conversation that was at work in
/// that folder at that moment. With none, or with two, nobody is said to have made it (D124).
fn authors(
    ctx: &Ctx,
    conn: &Connection,
    seen: &BTreeMap<String, Status>,
    now: i64,
) -> rusqlite::Result<()> {
    let mut settled = lock(&ctx.federation.cloud.settled);
    settle(conn, seen, &mut settled, now)
}

fn settle(
    conn: &Connection,
    seen: &BTreeMap<String, Status>,
    settled: &mut HashSet<String>,
    now: i64,
) -> rusqlite::Result<()> {
    let mut unknown: HashMap<&str, (&Born, &str)> = HashMap::new();
    let mut told: HashSet<String> = HashSet::new();
    for (project, status) in seen {
        for born in status.folders.iter().flat_map(|f| &f.commits) {
            if settled.contains(&born.sha) {
                told.insert(born.sha.clone());
            } else if !author(conn, &born.sha)? {
                unknown.entry(&born.sha).or_insert((born, project));
            }
        }
    }
    if !unknown.is_empty() {
        let sessions = sessions(conn)?;
        for (born, project) in unknown.into_values() {
            let mut at_it = vec![];
            for session in sessions
                .iter()
                .filter(|s| s.keys.contains(&born.folder_key))
            {
                if at_work(conn, &session.id, born.at)? {
                    at_it.push(session);
                }
            }
            if let [one] = at_it[..] {
                made(
                    conn,
                    &born.sha,
                    &one.id,
                    one.project.as_deref().unwrap_or(project),
                    born.at,
                )?;
            } else if born.at < now - SETTLED_MS {
                told.insert(born.sha.clone());
            }
        }
    }
    *settled = told;
    // A squash GitHub made: the one that is live has the author of its pull request.
    for live in seen
        .values()
        .flat_map(|s| &s.folders)
        .flat_map(|f| &f.projects)
        .flat_map(|p| &p.environments)
        .filter_map(|e| e.current.as_ref())
    {
        if let (Some(sha), Some(head)) = (&live.sha, &live.pull_head) {
            conn.execute(
                "INSERT OR IGNORE INTO commit_made (sha, activity_id, project_id, at)
                 SELECT ?1, activity_id, project_id, ?3 FROM commit_made WHERE sha = ?2",
                params![sha, head, now],
            )?;
        }
    }
    Ok(())
}

fn made(
    conn: &Connection,
    sha: &str,
    activity: &str,
    project: &str,
    at: i64,
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO commit_made (sha, activity_id, project_id, at) VALUES (?1, ?2, ?3, ?4)",
        params![sha, activity, project, at],
    )
    .map(|_| ())
}

/// The commits of the last 14 days whose author is work of a shared project, newest first.
pub(super) fn made_by(
    conn: &Connection,
    projects: &BTreeMap<String, SharedProject>,
    now: i64,
) -> rusqlite::Result<Vec<(String, String)>> {
    let mut statement = conn.prepare_cached(
        "SELECT m.sha, m.activity_id, a.project_id FROM commit_made m
         JOIN activities a ON a.id = m.activity_id WHERE m.at >= ?1 ORDER BY m.at DESC, m.sha",
    )?;
    let rows = statement
        .query_map([now - MADE_MS], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get::<_, Option<String>>(2)?.unwrap_or_default(),
            ))
        })?
        .collect::<rusqlite::Result<Vec<(String, String, String)>>>()?;
    Ok(rows
        .into_iter()
        .filter(|(_, _, project)| projects.contains_key(project))
        .map(|(sha, activity, _)| (sha, activity))
        .collect())
}

// --- what the person says of the links ----------------------------------------------------------------

/// iii cloud projects a project of this machine belongs to, or does not, whatever its folders say.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Links {
    /// Ids of iii cloud projects to link.
    pub add: Vec<String>,
    /// Ids of iii cloud projects that are not of this one.
    pub remove: Vec<String>,
}

pub type Changes = BTreeMap<String, Links>;

fn links(store: &Store) -> Changes {
    store
        .setting(LINKS)
        .ok()
        .flatten()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// The ids as iii cloud writes them; `None` when one is not an id.
fn parsed(ids: &[String]) -> Option<BTreeSet<String>> {
    ids.iter()
        .map(|id| uuid::Uuid::parse_str(id).ok().map(|id| id.to_string()))
        .collect()
}

/// Takes the person's word on the links: what is added must be a project they can open in iii
/// cloud. The caller answers for who asks, and holds [`super::State`]'s `setting`.
pub(super) async fn set_links(ctx: &Ctx, changes: Changes) -> Result<(), Error> {
    let mut known = super::known_projects(ctx).await;
    if changes.keys().any(|id| !known.iter().any(|(k, _)| k == id)) {
        known = super::known_projects_now(ctx).await;
    }
    let mut kept = links(&ctx.store);
    let mut asked: BTreeSet<String> = BTreeSet::new();
    for (project, change) in &changes {
        if !known.iter().any(|(id, _)| id == project) {
            return Err(remote(
                "not_found",
                format!("The harness has no project {project}."),
            ));
        }
        let (Some(add), Some(remove)) = (parsed(&change.add), parsed(&change.remove)) else {
            return Err(remote(
                "invalid_request",
                "cloud_links takes the ids of projects of iii cloud.",
            ));
        };
        let links = kept.entry(project.clone()).or_default();
        links.add.retain(|id| !remove.contains(id));
        links.remove.retain(|id| !add.contains(id));
        for id in remove {
            if !links.remove.contains(&id) {
                links.remove.push(id);
            }
        }
        for id in add {
            // The last one chosen comes first; one that was chosen already keeps its place.
            if !links.add.contains(&id) {
                links.add.insert(0, id.clone());
                asked.insert(id);
            }
        }
        if links.add.len() > PROJECTS_MAX {
            return Err(remote(
                "invalid_request",
                format!("A project is linked to at most {PROJECTS_MAX} projects of iii cloud."),
            ));
        }
    }
    kept.retain(|_, links| *links != Links::default());
    if !asked.is_empty() {
        readable(ctx, asked.into_iter().collect()).await?;
    }
    ctx.store
        .set_setting(LINKS, &json!(kept).to_string())
        .map_err(super::db)?;
    ctx.federation.cloud.kick();
    ctx.federation.announce_again();
    Ok(())
}

/// Whether the person's account in iii cloud has every one of these projects.
async fn readable(ctx: &Ctx, ids: Vec<String>) -> Result<(), Error> {
    for few in ids.chunks(PROJECTS_MAX) {
        let links = Links {
            add: few.to_vec(),
            remove: vec![],
        };
        let status = ask(ctx, &[NOWHERE.to_owned()], &links, LINK_TIMEOUT_MS)
            .await
            .map_err(|fail| match fail {
                Fail::Missing => remote(
                    "worker_missing",
                    "The iii-cloud worker of this machine is missing or too old to link a project.",
                ),
                Fail::Quiet => remote(
                    "worker_silent",
                    "The iii-cloud worker did not answer. Try again in a moment.",
                ),
            })?;
        match status.account.as_str() {
            "connected" => {}
            "unreachable" => {
                return Err(remote(
                    "unreachable",
                    "iii cloud did not answer. Try again in a moment.",
                ));
            }
            "error" => {
                return Err(remote(
                    "cloud_error",
                    "iii cloud answered with an error. Try again in a moment.",
                ));
            }
            _ => {
                return Err(remote(
                    "signed_out",
                    "Sign in to iii cloud with the browser on this machine first.",
                ));
            }
        }
        let found = status.folders.iter().flat_map(|f| &f.projects);
        let found: HashSet<&str> = found.map(|p| p.id.as_str()).collect();
        if let Some(id) = few.iter().find(|id| !found.contains(id.as_str())) {
            return Err(remote(
                "not_found",
                format!("Your account in iii cloud has no project {id}."),
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHOP: &str = "a0000000-0000-4000-8000-000000000001";
    const BLOG: &str = "a0000000-0000-4000-8000-000000000002";

    fn status(value: Value) -> Status {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn a_project_says_each_repository_once_and_never_a_folder() {
        let project = |id: &str, env: &str, count: u32| {
            json!({ "id": id, "name": "Shop", "environments": [{ "id": env, "not_live": {
                "served": "abc", "count": count, "on_github": 1,
                "commits": (0..12).map(|i| json!({ "sha": "s", "message": format!("c{i}\u{7}") })).collect::<Vec<_>>(),
            } }, { "id": "quiet" }] })
        };
        let folder = |path: &str,
                      repository: Option<&str>,
                      why: Option<&str>,
                      projects: Vec<Value>| {
            json!({ "folder": path, "root": path, "repository": repository, "why": why,
                "checkout": repository.map(|_| json!({ "branch": "main", "head": "abc", "changed": 2, "unpushed": 1 })),
                "projects": projects })
        };
        let status = status(json!({ "account": "connected", "new_field": 1, "folders": [
            folder("/home/ada/shop", Some("ada/shop"), None, vec![project(SHOP, "e1", 3)]),
            folder("/home/ada/shop-2", Some("ada/shop"), None, vec![project(SHOP, "e1", 9), project(BLOG, "e2", 0)]),
            folder("/home/ada/notes", None, Some("no_git"), vec![]),
            folder("/home/ada/more", None, Some("no_git"), vec![]),
        ] }));
        assert_eq!(ids(&status), [SHOP, BLOG]);
        let places = json!(places_of(&status));
        assert!(!places.to_string().contains("/home"), "{places}");
        assert_eq!(places.as_array().unwrap().len(), 2, "{places}");
        let first = &places[0];
        assert_eq!(first["cloud"], json!([SHOP, BLOG]));
        assert_eq!(
            first["not_live"]["e1"]["count"], 9,
            "the folder with more commits speaks"
        );
        assert_eq!(first["not_live"]["e2"]["count"], 0);
        assert!(first["not_live"].get("quiet").is_none());
        let subjects = first["not_live"]["e1"]["first"].as_array().unwrap();
        assert_eq!((subjects.len(), &subjects[0]), (10, &json!("c0")));
        assert_eq!(
            places[1],
            json!({ "repository": null, "why": "no_git", "cloud": [], "branch": null, "head": null,
                "changed": 0, "unpushed": 0, "not_live": {} })
        );
    }

    /// "Up to date" is of every folder of the repository: what is pending in one of them is pending, and
    /// one that git did not count, or did not compare, leaves it not known.
    #[test]
    fn a_place_is_up_to_date_only_when_every_folder_of_it_is() {
        let folder = |root: &str, changed: u32, counted_at: Value, count: Value| {
            let not_live = count
                .is_u64()
                .then(|| json!({ "served": "abc", "count": count }));
            json!({ "folder": root, "root": root, "repository": "ada/shop",
                "checkout": { "branch": root, "head": root, "changed": changed, "unpushed": count.as_u64().unwrap_or(0),
                    "counted_at": counted_at },
                "projects": [{ "id": SHOP, "environments": [{ "id": "e1", "production": true,
                    "current": { "id": "d41", "number": 41, "sha": "abc" }, "not_live": not_live }] }] })
        };
        let place = |folders: Vec<Value>| {
            let places = json!(places_of(&status(json!({ "folders": folders }))));
            assert_eq!(places.as_array().unwrap().len(), 1, "{places}");
            places[0].clone()
        };
        let none = Value::Null;
        // Nothing pending is said, with the commit that is live and when it was counted.
        let clean = place(vec![folder("/a", 0, json!(50), json!(0))]);
        assert_eq!(
            (&clean["changed"], &clean["counted_at"]),
            (&json!(0), &json!(50))
        );
        assert_eq!(
            (
                &clean["not_live"]["e1"]["count"],
                &clean["not_live"]["e1"]["served"]
            ),
            (&json!(0), &json!("abc"))
        );
        // The other folder has work: its files are added, and its commits are the ones said.
        let two = place(vec![
            folder("/a", 1, json!(50), json!(0)),
            folder("/b", 2, json!(40), json!(3)),
        ]);
        assert_eq!(
            (&two["changed"], &two["unpushed"], &two["counted_at"]),
            (&json!(3), &json!(3), &json!(40))
        );
        assert_eq!(
            (&two["branch"], &two["not_live"]["e1"]["count"]),
            (&json!("/b"), &json!(3))
        );
        // Two folders of the project in one checkout are counted once.
        let one = place(vec![
            folder("/a", 2, json!(50), json!(0)),
            folder("/a", 2, json!(50), json!(0)),
        ]);
        assert_eq!(one["changed"], 2);
        // One was not counted: the place was not either.
        let half = place(vec![
            folder("/a", 0, json!(50), json!(0)),
            folder("/b", 0, none.clone(), json!(0)),
        ]);
        assert_eq!(half.get("counted_at"), None, "{half}");
        // One was not compared with what is live: "none is missing" is not said of the two. That some
        // are missing still is.
        let unknown = place(vec![
            folder("/a", 0, json!(50), json!(0)),
            folder("/b", 0, json!(50), none.clone()),
        ]);
        assert_eq!(unknown["not_live"], json!({}));
        let missing = place(vec![
            folder("/a", 0, json!(50), json!(2)),
            folder("/b", 0, json!(50), none),
        ]);
        assert_eq!(missing["not_live"]["e1"]["count"], 2);
    }

    /// The folder is counted every minute: the same count is no news, and not counting is.
    #[test]
    fn a_count_holds_while_git_is_quiet_for_a_while_and_its_hour_is_no_change() {
        let folder = |head: &str, changed: u32, counted_at: Value| {
            status(
                json!({ "folders": [{ "folder": "/a", "root": "/a", "repository": "ada/shop",
                "checkout": { "branch": "main", "head": head, "changed": changed, "counted_at": counted_at } }] }),
            )
        };
        let quiet = Value::Null;
        assert!(folder("abc", 2, json!(50)) == folder("abc", 2, json!(60_050)));
        assert!(folder("abc", 2, json!(50)) != folder("abc", 3, json!(60_050)));
        assert!(folder("abc", 0, json!(50)) != folder("abc", 0, quiet.clone()));
        let places = |of: &Status| places_of(of);
        assert!(
            places(&folder("abc", 2, json!(50))) == places(&folder("abc", 2, json!(60_050))),
            "nor is it for the sealed set"
        );

        // Git says where the folder is and does not count: the count it had is still the one.
        let known = folder("abc", 2, json!(50));
        let mut now = folder("abc", 0, quiet.clone());
        keep_known(&mut now, Some(&known));
        assert_eq!(json!(places(&now))[0]["changed"], 2);
        assert_eq!(json!(places(&now))[0]["counted_at"], 50);
        // On another commit it is not.
        let mut moved = folder("def", 0, quiet);
        keep_known(&mut moved, Some(&known));
        assert_eq!(json!(places(&moved))[0].get("counted_at"), None);
        // Nor is it one of too long ago.
        forget_old_counts(&mut now, 50 + COUNT_LASTS_MS);
        assert_eq!(json!(places(&now))[0]["counted_at"], 50);
        forget_old_counts(&mut now, 51 + COUNT_LASTS_MS);
        assert_eq!(json!(places(&now))[0].get("counted_at"), None);
    }

    /// The browser opens the fixture with the same fields.
    #[test]
    fn a_place_has_the_fields_of_the_fixture() {
        let fixture: Value =
            serde_json::from_str(include_str!("../../tests/fixtures/names-v1-places.json"))
                .unwrap();
        let fields =
            |value: &Value| -> Vec<String> { value.as_object().unwrap().keys().cloned().collect() };
        let first = |places: &Value| {
            places["not_live"]
                .as_object()
                .unwrap()
                .values()
                .next()
                .cloned()
        };
        let said = json!(places_of(&status(
            json!({ "folders": [{ "projects": [{ "environments": [
            { "id": "e", "not_live": { "served": "s" } },
        ] }] }] })
        )));
        let expected = &fixture["joined"]["places"]["prj_1"][0];
        assert_eq!(fields(&said[0]), fields(expected));
        assert_eq!(
            fields(&first(&said[0]).unwrap()),
            fields(&first(expected).unwrap())
        );
    }

    /// Up to date, not counted, and with work that is only here: as the browser opens them.
    #[test]
    fn a_place_says_when_it_was_counted_as_the_fixture_does() {
        let fixture: Value =
            serde_json::from_str(include_str!("../../tests/fixtures/names-v1-details.json"))
                .unwrap();
        let places = fixture["joined"]["places"].as_object().unwrap().values();
        for place in places.flat_map(|places| places.as_array().unwrap()) {
            let environments: Vec<Value> = place["not_live"]
                .as_object()
                .unwrap()
                .iter()
                .map(|(id, behind)| {
                    let mut not_live = behind.clone();
                    let commits = behind["first"].as_array().unwrap().iter();
                    not_live["commits"] = commits
                        .zip(behind["first_shas"].as_array().unwrap())
                        .map(|(message, sha)| json!({ "sha": sha, "message": message }))
                        .collect();
                    json!({ "id": id, "not_live": not_live })
                })
                .collect();
            let said = places_of(&status(json!({ "folders": [{
                "folder": "/work/a", "root": "/work/a", "repository": place["repository"], "checkout": place,
                "projects": [{ "id": place["cloud"][0], "environments": environments }],
            }] })));
            assert_eq!(json!(said), json!([place]));
        }
    }

    /// `ada` works in `/shop`, `bob` in a folder of it, `eve` elsewhere; `sub` is under `ada`.
    fn store() -> Store {
        let store = Store::open_in_memory().unwrap();
        store
            .with_conn(|c| {
                for (id, parent, key, around) in [
                    ("ada", None, Some("shop"), "home"),
                    ("sub", Some("ada"), None, ""),
                    ("bob", None, Some("shop-web"), "shop,home"),
                    ("eve", None, Some("else"), "home"),
                ] {
                    let attributes = key.map_or(json!({}), |k| {
                        json!({ "workspace_key": k, "workspace_ancestors": around })
                    });
                    c.execute(
                        "INSERT INTO activities (id, kind, project_id, parent_id, attributes)
                         VALUES (?1, 'agent.session', ?2, ?3, ?4)",
                        params![id, format!("of-{id}"), parent, attributes.to_string()],
                    )?;
                }
                for (id, at, kind, to) in [
                    ("ada", 1_000, "created", "running"),
                    ("ada", 10_500, "state", "completed"),
                    ("bob", 20_000, "created", "completed"),
                    ("bob", 20_400, "health", "running"),
                    ("sub", 30_000, "created", "running"),
                    ("sub", 40_000, "state", "completed"),
                    ("bob", 50_700, "state", "running"),
                    ("ada", 60_000, "state", "running"),
                    ("eve", 60_000, "created", "running"),
                ] {
                    c.execute(
                        "INSERT INTO history (activity_id, at, type, to_value) VALUES (?1, ?2, ?3, ?4)",
                        params![id, at, kind, to],
                    )?;
                }
                Ok(())
            })
            .unwrap();
        store
    }

    #[test]
    fn a_commit_has_the_author_that_was_at_work_there_and_none_when_two_were() {
        let store = store();
        let born =
            |sha: &str, at: i64, key: &str| json!({ "sha": sha, "at": at, "folder_key": key });
        let mut seen = BTreeMap::from([(
            "p".to_owned(),
            status(json!({ "folders": [{
                "commits": [
                    born("ada", 2_000, "shop"),
                    born("ends", 10_000, "shop"),
                    born("person", 11_000, "shop"),
                    born("sub", 35_000, "shop"),
                    born("starts", 50_000, "shop"),
                    born("both", 61_000, "shop"),
                    born("eve", 61_000, "else"),
                    born("nobody", 61_000, "unknown"),
                ],
                "projects": [{ "environments": [
                    { "current": { "sha": "squash", "pull_head": "sub" } },
                    { "current": { "sha": "stranger", "pull_head": "not-made-here" } },
                    { "current": { "sha": "both", "pull_head": null } },
                ] }],
            }] })),
        )]);
        let mut settled = HashSet::new();
        let who = || -> BTreeMap<String, String> {
            store
                .with_conn(|c| {
                    c.prepare("SELECT sha, activity_id || ' ' || project_id FROM commit_made")?
                        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                        .collect()
                })
                .unwrap()
        };
        let pass = |seen: &BTreeMap<String, Status>, settled: &mut HashSet<String>, now| {
            store.with_tx(|c| settle(c, seen, settled, now)).unwrap()
        };
        pass(&seen, &mut settled, 62_000);
        let expected = [
            ("ada", "ada of-ada"),
            ("ends", "ada of-ada"),
            ("eve", "eve of-eve"),
            ("squash", "ada of-ada"),
            ("starts", "bob of-bob"),
            ("sub", "ada of-ada"),
        ]
        .map(|(sha, by)| (sha.to_owned(), by.to_owned()));
        assert_eq!(who(), BTreeMap::from(expected));
        assert!(settled.is_empty(), "a recent one is looked at again");
        pass(&seen, &mut settled, 1_000_000);
        let old = ["both", "nobody", "person"].map(str::to_owned);
        assert_eq!(settled, HashSet::from(old));
        assert_eq!(who().len(), 6, "and it stays without an author");
        // A commit that left the reflogs is not kept in the memory of what was settled.
        seen.get_mut("p").unwrap().folders[0].commits.clear();
        pass(&seen, &mut settled, 1_000_000);
        assert!(settled.is_empty());
        // The set says the ones of the shared projects of the last 14 days, newest first.
        let shared = |id: &str| {
            BTreeMap::from([(
                id.to_owned(),
                SharedProject {
                    name: "x".into(),
                    since_seq: 0,
                    since_at: None,
                },
            )])
        };
        let told = |id: &str, now| {
            store
                .with_conn(|c| made_by(c, &shared(id), now))
                .unwrap()
                .into_iter()
                .map(|(sha, by)| format!("{sha} {by}"))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            told("of-ada", 62_000),
            ["squash ada", "sub ada", "ends ada", "ada ada"]
        );
        assert_eq!(told("of-ada", MADE_MS + 30_000).len(), 2);
        assert!(told("p", 62_000).is_empty());
    }

    #[test]
    fn a_folder_git_did_not_answer_in_keeps_what_was_known_of_it() {
        let folder = |path: &str, root: Option<&str>, why: Option<&str>| json!({ "folder": path, "root": root, "why": why });
        let known = status(
            json!({ "folders": [folder("/a", Some("/a"), None), folder("/b", Some("/b"), None)] }),
        );
        let mut fresh = status(json!({ "folders": [
            folder("/a", None, None), folder("/b", None, Some("no_folder")), folder("/c", None, None),
        ] }));
        keep_known(&mut fresh, Some(&known));
        let roots: Vec<Option<&str>> = fresh.folders.iter().map(|f| f.root.as_deref()).collect();
        assert_eq!(roots, [Some("/a"), None, None]);
    }

    #[test]
    fn only_what_may_move_the_link_is_read_again() {
        for (kind, matter) in [
            (json!("deploy"), true),
            (json!("project"), true),
            (json!("connection"), true),
            (json!("alerts"), true),
            (json!("agent"), true),
            (json!("queue"), true),
            (json!("a_newer_one"), true),
            (Value::Null, true),
            (json!("check"), false),
            (json!("run"), false),
            (json!("secret"), false),
            (json!("machine"), false),
        ] {
            assert_eq!(
                matters(&json!({ "output": { "kind": kind } })),
                matter,
                "{kind}"
            );
        }
        assert!(matters(&json!({ "output": null })), "the end of a turn");
    }
}
