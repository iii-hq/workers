//! `shell::worktree::sweep`: the worktrees nobody uses any more.

use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::aside::{UNDER_WAY, all_back, is_under_way};
use super::create::allowed;
use super::elsewhere::Remotes;
use super::git::{At, hold};
use super::list::{Listed, Repository, listed, real, refuse};
use super::mark::{self, Marks};
use super::named::named;
use super::remove::{Fate, Order, Removed, set_right, take_away};
use crate::config::ShellConfig;
use crate::fs::error::FsError;
use crate::pty::PtyManager;

pub const SWEEP_FN_ID: &str = "shell::worktree::sweep";

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SweepRequest {
    /// Any folder inside the repository, or inside one of its worktrees.
    pub path: String,
    /// The folders chats still work in, as absolute paths. A worktree that is
    /// one of them, or has one inside, stays.
    pub in_use: Vec<String>,
    /// Only worktrees last used longer ago than this many days go.
    pub unused_days: NonZeroU32,
    /// Only say what would happen.
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Debug, Default, Serialize, JsonSchema, PartialEq, Eq)]
pub struct SweepResponse {
    pub removed: Vec<Removed>,
    /// The other worktrees `shell::worktree::create` made. One it did not
    /// make is in neither list.
    pub kept: Vec<Kept>,
}

#[derive(Debug, Serialize, JsonSchema, PartialEq, Eq)]
pub struct Kept {
    /// The worktree's folder.
    pub path: String,
    /// One sentence for the person.
    pub why: String,
    /// It was not used for `unused_days`: only what would be lost keeps it, and
    /// `shell::worktree::free` can take what a build makes again. Left out
    /// otherwise.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unused: bool,
}

struct Rule {
    in_use: Vec<PathBuf>,
    unused_days: u32,
    now: SystemTime,
    /// See [`on_the_way`].
    led_to: Vec<PathBuf>,
    remotes: Remotes,
    terminals: Option<PtyManager>,
    dry_run: bool,
}

/// With `terminals`, one that is open in a worktree keeps it.
pub async fn sweep(
    req: SweepRequest,
    cfg: Arc<ShellConfig>,
    terminals: Option<PtyManager>,
) -> Result<SweepResponse, FsError> {
    sweep_at(req, cfg, terminals, SystemTime::now()).await
}

async fn sweep_at(
    req: SweepRequest,
    cfg: Arc<ShellConfig>,
    terminals: Option<PtyManager>,
    now: SystemTime,
) -> Result<SweepResponse, FsError> {
    // One that cannot be understood could be any of the worktrees.
    if let Some(folder) = req.in_use.iter().find(|f| !Path::new(f).is_absolute()) {
        return Err(refuse(format!(
            "in_use: {folder:?} is not an absolute path"
        )));
    }
    let mut rule = Rule {
        in_use: req.in_use.iter().map(PathBuf::from).collect(),
        led_to: Vec::new(),
        unused_days: req.unused_days.get(),
        now,
        remotes: Remotes::default(),
        terminals,
        dry_run: req.dry_run,
    };
    let found = named(&req.path, &cfg).await?;
    let Repository {
        main,
        common,
        mut all,
    } = Repository::of(found, &cfg).await?;
    let repo = At {
        dir: &main,
        cfg: &cfg,
    };
    // All of them first: a folder in use can be a link in one of the others.
    if !req.dry_run && all_back(repo, &all).await? {
        all = listed(repo).await?;
    }
    let marks = Marks::read(&common);

    // As they lead now: once a worktree went, those through it lead nowhere.
    rule.led_to = on_the_way(&rule.in_use).collect();
    let mut answer = SweepResponse::default();
    for wt in &all {
        let folder = real(&wt.path);
        if marks.of(&folder).is_none() {
            continue;
        }
        let _one_at_a_time = hold(&folder).await;
        // What is wrong with one is no reason to leave the others.
        let (why, unused) = match look_at(repo, &common, &folder, &rule).await {
            Ok(None) => continue,
            Ok(Some(Fate::Goes(removed))) => {
                answer.removed.push(removed);
                continue;
            }
            Ok(Some(Fate::Stays(why))) => (why, false),
            Ok(Some(Fate::Unused(why))) => (why, true),
            Err(e) => (e.message, false),
        };
        let path = wt.path.to_string_lossy().into_owned();
        answer.kept.push(Kept { path, why, unused });
    }
    Ok(answer)
}

/// `None` when it went while this waited for it.
async fn look_at(
    repo: At<'_>,
    common: &Path,
    folder: &Path,
    rule: &Rule,
) -> Result<Option<Fate>, FsError> {
    let all = listed(repo).await?;
    let found = all.iter().find(|wt| real(&wt.path) == folder);
    let (Some(wt), Some(marked)) = (found, mark::of(common, folder)) else {
        return Ok(None);
    };
    allowed(folder, repo.cfg)?;
    if !rule.dry_run {
        set_right(folder, &marked)?;
    } else if is_under_way(&marked.admin) {
        return Ok(Some(Fate::Stays(UNDER_WAY.into())));
    }
    let here = comparable(folder);
    // Not the other way round: one chat in the home folder would keep them all.
    // What it did in a worktree left its traces there, or changes.
    // Looked up only now: a link into this one leads nowhere while it is aside.
    let is_here = |folder: &PathBuf| folder.starts_with(&here);
    let in_use =
        || rule.led_to.iter().any(is_here) || on_the_way(&rule.in_use).any(|f| is_here(&f));
    if in_use() {
        return Ok(Some(Fate::Stays("it is in use".into())));
    }
    // One that leads nowhere can be such a link, while another worktree is
    // aside: then nobody can tell where it led.
    let lost = |used: &PathBuf| used.metadata().is_err();
    let aside = |other: &&Listed| {
        let marked = mark::of(common, &real(&other.path));
        marked.is_some_and(|marked| is_under_way(&marked.admin))
    };
    if rule.in_use.iter().any(lost)
        && let Some(other) = all.iter().filter(|o| o.path != wt.path).find(aside)
    {
        return Ok(Some(Fate::Stays(format!(
            "a folder in use could lead here through {}, which is being removed",
            other.path.display()
        ))));
    }
    // The other one can have come back between the two questions.
    if in_use() {
        return Ok(Some(Fate::Stays("it is in use".into())));
    }
    let unused = Duration::from_secs(u64::from(rule.unused_days) * 86_400);
    // A time still to come is a clock that was set back: nothing to go by.
    let old = last_use(folder, &marked.admin)
        .and_then(|last| rule.now.duration_since(last).ok())
        .is_some_and(|age| age > unused);
    if !old {
        return Ok(Some(Fate::Stays(match rule.unused_days {
            1 => "it was used in the last day".into(),
            days => format!("it was used in the last {days} days"),
        })));
    }
    let order = Order {
        remotes: &rule.remotes,
        terminals: rule.terminals.as_ref(),
        nobody_there: false,
        dry_run: rule.dry_run,
    };
    Ok(Some(
        match take_away(repo, &all, wt, &marked, &order).await? {
            Fate::Stays(why) => Fate::Unused(why),
            fate => fate,
        },
    ))
}

/// Where these lead, and every folder on the way there: one of them can be in
/// one worktree and lead into another.
fn on_the_way(in_use: &[PathBuf]) -> impl Iterator<Item = PathBuf> + '_ {
    let on_the_way = in_use.iter().flat_map(|used| used.ancestors());
    on_the_way.map(comparable)
}

/// Without links, and in lower case: on many disks two spellings are the same
/// folder, and where they are not, one worktree too many stays.
fn comparable(path: &Path) -> PathBuf {
    PathBuf::from(real(path).to_string_lossy().to_lowercase())
}

/// The newest time of what a use leaves behind.
pub(super) fn last_use(folder: &Path, admin: &Path) -> Option<SystemTime> {
    let time = |path: PathBuf| path.symlink_metadata().ok()?.modified().ok();
    traces(folder, admin).into_iter().filter_map(time).max()
}

/// Git's own files, which change with a commit, a switch, a fetch or something
/// staged; the mark, for when the worktree was made or opened again; and the
/// folder with what is directly in it, for builds and other ignored files. An
/// edit further down leaves no trace here, but it is an uncommitted change.
fn traces(folder: &Path, admin: &Path) -> Vec<PathBuf> {
    let git = [
        "HEAD",
        "index",
        "logs/HEAD",
        "ORIG_HEAD",
        "FETCH_HEAD",
        "COMMIT_EDITMSG",
        mark::FILE,
    ];
    let mut traces: Vec<PathBuf> = git.iter().map(|file| admin.join(file)).collect();
    traces.push(folder.to_path_buf());
    let entries = folder.read_dir().into_iter().flatten().flatten();
    traces.extend(entries.map(|entry| entry.path()));
    traces
}

// Elsewhere it keeps them all.
#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
#[path = "sweep_tests.rs"]
mod tests;
