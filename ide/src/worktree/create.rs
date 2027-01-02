//! `shell::worktree::create`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::aside::all_back;
use super::base::{self, Remote, Start};
use super::clone_dir;
use super::disk::{self, DiskUse};
use super::elsewhere;
use super::fast_checkout::{CheckoutCache, Filled};
use super::git::{At, Left, Output, QUICK, git, git_for, hold_for};
use super::hooks::{Hooks, hooks_of, run_hook};
use super::kept;
use super::list::{Listed, cannot, drop_branch, holder, listed, real, refuse};
use super::mark::{self, Mark};
use super::named::{Named, named};
use super::packages;
use super::setup::{CHECKOUT, FETCH, Setup, Status, cancelled};
use super::unfinished::{self, Found};
use crate::config::ShellConfig;
use crate::fs::error::FsError;
use crate::functions::workspace::is_denylisted;

pub const CREATE_FN_ID: &str = "shell::worktree::create";

/// Writing the files of a very large repository, and its `post-checkout` hook.
pub(super) const CHECKOUT_LIMIT: Duration = Duration::from_secs(600);

/// Its folder is still there: it could not be taken back, or git could not be
/// asked about it. A cancel never makes "nothing is left" of this one.
const LEFT: &str = "S226";

// Like every request type here, NOT `deny_unknown_fields`: the engine injects
// `_caller_worker_id` into every call's payload.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateRequest {
    /// Any folder inside the repository, or inside one of its worktrees.
    pub path: String,
    /// The worktree's branch. An existing branch is checked out as it is; a
    /// new name becomes a new branch. Left out, a new `chat-<id>` branch.
    #[serde(default)]
    pub branch: Option<String>,
    /// Where a new branch starts: a branch, tag or commit. Left out, the
    /// repository's default branch.
    #[serde(default)]
    pub base: Option<String>,
    /// Fetch the base branch first and start from the remote's newest commit
    /// (default). `false` starts from what is here.
    #[serde(default = "yes")]
    pub from_remote: bool,
    /// An id of the caller's choice, new for every worktree. With it,
    /// `shell::worktree::setup::get`, `::cancel` and `::on-changed` follow
    /// this call.
    #[serde(default)]
    pub setup: Option<String>,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
pub struct CreateResponse {
    /// The worktree's folder.
    pub path: String,
    /// Where to go on: the subfolder `path` was asked for, inside the
    /// worktree. The worktree's own folder when it has no such subfolder.
    pub folder: String,
    pub branch: String,
    /// `false` when the branch already had this worktree.
    pub created: bool,
    /// What a new branch started from, such as `origin/main`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    /// The commit a new branch started from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// Something the person should know, in one sentence: the remote could
    /// not be fetched, local commits were left out, or a hook failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// What the new worktree's files take. Left out for one that was there
    /// before, and when it is not known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disk: Option<DiskUse>,
}

/// `cwd`'s subfolder below the checkout it is in, looked up in `worktree`.
fn same_subfolder(checkouts: &[Listed], cwd: &Path, worktree: &Path, cfg: &ShellConfig) -> String {
    let below = checkouts
        .iter()
        .filter_map(|wt| cwd.strip_prefix(&wt.path).ok())
        .min_by_key(|below| below.components().count());
    let folder = below
        .map(|below| worktree.join(below))
        .and_then(|folder| folder.canonicalize().ok())
        .filter(|folder| folder.is_dir() && folder.starts_with(worktree))
        .filter(|folder| allowed(folder, cfg).is_ok())
        .unwrap_or_else(|| worktree.to_path_buf());
    folder.to_string_lossy().into_owned()
}

/// `<repo>.<branch>` beside the main checkout, with `/` in the branch as `-`.
/// A bare `<repo>.git` stands for `<repo>`.
pub(super) fn folder_for(main: &Path, branch: &str) -> PathBuf {
    let main = main.to_string_lossy();
    let repo = main.strip_suffix(".git").unwrap_or(&main);
    PathBuf::from(format!("{repo}.{}", branch.replace(['/', '\\'], "-")))
}

/// Only names that stand for themselves: git expands `@{-1}` and the like
/// into another branch's name.
async fn plain_name(repo: At<'_>, name: &str) -> Result<String, FsError> {
    let name = name.trim();
    let out = git(repo, &["check-ref-format", "--branch", name], QUICK).await?;
    if out.line() == Some(name) {
        Ok(name.to_string())
    } else {
        Err(refuse(format!("{name} is not a plain branch name")))
    }
}

/// Inside `fs.host_roots` when they are set, and never a denied folder:
/// nothing could work in a worktree placed anywhere else.
pub(crate) fn allowed(folder: &Path, cfg: &ShellConfig) -> Result<(), FsError> {
    let (roots, denied) =
        crate::exec::policy::jail_inputs(cfg).map_err(|e| FsError::new("S216", e.message))?;
    let real = crate::fs::host::confine_path(&folder.to_string_lossy(), &roots, &denied)?;
    // A denied folder counts however it is named.
    if is_denylisted(&real, cfg) {
        return Err(FsError::not_found_or_denied(&folder.to_string_lossy()));
    }
    Ok(())
}

/// With `cache`, the files of the new worktree share their disk space with a
/// checkout kept for that, where the disk can do it. `setup` hears each step,
/// and can end it.
pub async fn create(
    req: CreateRequest,
    cfg: Arc<ShellConfig>,
    cache: Option<Arc<CheckoutCache>>,
    setup: Option<Setup>,
) -> Result<CreateResponse, FsError> {
    let mut made = make(req, cfg, cache, setup.as_ref()).await;
    if let Some(setup) = setup {
        // Whatever it was that the cancel cut short, but not what it left.
        if made.as_ref().is_err_and(|e| e.code != LEFT) && setup.is_cancelled() {
            made = Err(cancelled());
        }
        setup.end(made.as_ref());
    }
    made
}

async fn make(
    req: CreateRequest,
    cfg: Arc<ShellConfig>,
    cache: Option<Arc<CheckoutCache>>,
    setup: Option<&Setup>,
) -> Result<CreateResponse, FsError> {
    let step = |id: &str, status: Status, detail: Option<&str>| {
        if let Some(setup) = setup {
            setup.step(id, status, detail);
        }
    };
    let Named {
        folder: cwd,
        main,
        all: mut worktrees,
    } = named(&req.path, &cfg).await?;
    let at = |dir| At { dir, cfg: &cfg };
    if all_back(at(&cwd), &worktrees).await? {
        worktrees = listed(at(&cwd)).await?;
    }
    // `<repo>.<branch>` beside a submodule would land in the superproject.
    if main.to_string_lossy().contains("/.git/") {
        return Err(cannot("worktrees of a submodule are not supported"));
    }
    let repo = at(&main);
    let branch = match &req.branch {
        Some(name) => plain_name(repo, name).await?,
        None => format!("chat-{}", &uuid::Uuid::new_v4().simple().to_string()[..8]),
    };
    let having = |all: &[Listed]| {
        let wt = all.iter().find(|wt| wt.branch.as_ref() == Some(&branch));
        wt.map(|wt| (wt.path.clone(), wt.folder_gone))
    };
    let (mut made_anew, mut from_inside) = (false, false);
    if let Some((there, _)) = having(&worktrees) {
        allowed(&there, &cfg)?;
        // Git lists it while its files are still being written. Whoever makes it
        // holds its folder until it is whole, or gone again.
        let Some(_made) = hold_for(&real(&there), setup).await else {
            return Err(cancelled());
        };
        let path = there.to_string_lossy().into_owned();
        if let Some(setup) = setup {
            setup.about(&branch, &path);
        }
        let all = listed(repo).await?;
        if let Some(wt) = all.iter().find(|wt| wt.branch.as_ref() == Some(&branch))
            && wt.path == there
            && there.is_dir()
        {
            made_anew = unfinished::settle(repo, wt).await? == Found::Nothing;
        }
        match having(&all).filter(|_| !made_anew) {
            // Git says nothing of a missing folder while the worktree is locked.
            Some((now, gone)) if now == there && (gone || !there.is_dir()) => {
                let first = if gone { "prune" } else { "unlock and prune" };
                return Err(refuse(format!(
                    "{branch} is still checked out at {path}, whose folder is gone; {first} that worktree first"
                )));
            }
            Some((now, _)) if now == there => {
                mark::touch(at(&there)).await;
                step(FETCH, Status::Skipped, None);
                step(CHECKOUT, Status::Skipped, Some("it is there already"));
                return Ok(CreateResponse {
                    folder: same_subfolder(&worktrees, &cwd, &there, &cfg),
                    path,
                    branch,
                    created: false,
                    base: None,
                    commit: None,
                    note: None,
                    disk: None,
                });
            }
            // Taken back meanwhile: this call makes its own.
            _ => {}
        }
        from_inside = made_anew && cwd.starts_with(&there);
    }
    // That folder is gone for now.
    let cwd: &Path = if from_inside { &main } else { &cwd };
    let folder = folder_for(repo.dir, &branch);
    let Some(one_at_a_time) = hold_for(&real(&folder), setup).await else {
        return Err(cancelled());
    };
    if folder.symlink_metadata().is_ok() {
        return Err(FsError::new(
            "S213",
            format!("{} already exists", folder.display()),
        ));
    }
    allowed(&folder, &cfg)?;
    let beside = folder.parent().unwrap_or(repo.dir);
    let room_note = if cfg.worktrees.keep_free_mb > 0 {
        let need = disk::need(at(cwd), repo, beside, cache.as_deref()).await;
        disk::check(beside, need, &cfg)?
    } else {
        None
    };
    if let Some(setup) = setup {
        setup.about(&branch, &folder.to_string_lossy());
    }

    let start = if base::exists(repo, &format!("refs/heads/{branch}")).await? {
        // An existing branch keeps its own history.
        if req.base.is_some() && !made_anew {
            return Err(refuse(format!("{branch} exists already; open it instead")));
        }
        step(FETCH, Status::Skipped, Some("the branch is there already"));
        None
    } else if req.base.is_none()
        && let Some(last) = kept::of(repo, &folder)
            .await?
            .filter(|last| last.branch == branch)
    {
        step(FETCH, Status::Skipped, Some("the branch is coming back"));
        if let Some(setup) = setup {
            setup.starts_from(&branch);
        }
        Some(Start {
            rev: last.commit.clone(),
            name: branch.clone(),
            commit: last.commit,
            note: Some(format!(
                "Started {branch} at its last commit before removal."
            )),
            remote: Remote::NotAsked,
        })
    } else {
        if req.from_remote {
            step(FETCH, Status::Running, None);
        }
        let start = base::resolve(repo, req.base.as_deref(), req.from_remote, setup).await?;
        match start.remote {
            Remote::Fetched => step(FETCH, Status::Done, Some(&start.name)),
            Remote::Missed => step(FETCH, Status::Warning, Some("not the newest")),
            Remote::NotAsked if req.from_remote => {
                step(FETCH, Status::Skipped, Some("no remote"));
            }
            Remote::NotAsked => step(FETCH, Status::Skipped, None),
        }
        if let Some(setup) = setup {
            setup.starts_from(&start.name);
        }
        Some(start)
    };
    if setup.is_some_and(Setup::is_cancelled) {
        // Nothing is made yet.
        return Err(cancelled());
    }
    step(CHECKOUT, Status::Running, None);
    let Added { shared, hook_note } = add(
        at(cwd),
        repo,
        &folder,
        &branch,
        start.as_ref(),
        cache.as_deref(),
        setup,
    )
    .await?;
    match hook_note {
        Some(_) => step(CHECKOUT, Status::Warning, Some("a hook failed")),
        None => step(CHECKOUT, Status::Done, None),
    }
    let made_at = start.as_ref().map(|start| start.commit.clone());
    // Without them no remote is asked later, and the worktree stays.
    let remotes = elsewhere::digests(repo).await.unwrap_or_default();
    let made = Mark::new(branch.clone(), made_at, remotes);
    mark::write(at(&folder), &made).await;
    let kept_note = match kept::after_create(repo, at(&folder), &branch).await {
        Ok(note) => note,
        Err(error) => {
            tracing::warn!(error = %error.message, "the note of an older worktree is still there");
            Some("Git could not check the last commit of the previous worktree.".into())
        }
    };
    let bytes = match shared {
        Some(own) => Some(own),
        None => disk::checkout_bytes(at(&folder)).await,
    };
    let shared = shared.is_some();
    if let Some(cache) = cache
        && disk::check(beside, bytes, &cfg).is_ok()
    {
        // Writes a whole checkout the first time: nobody waits for it.
        let folder = folder.clone();
        let cfg = cfg.clone();
        tokio::spawn(async move { cache.remember(&folder, &cfg).await });
    }
    let mut notes: Vec<String> = Vec::new();
    if made_anew {
        notes.push("An earlier try had stopped before its files were written.".into());
    }
    let (base, commit) = match start {
        Some(start) => {
            notes.extend(start.note);
            // A branch given by name can have moved on until git read it.
            let commit = match base::commit_of(at(&folder), "HEAD").await {
                Ok(head) => head.or(Some(start.commit)),
                // The worktree is there all the same: a hook can break the
                // repository's settings after git wrote every file.
                Err(_) => {
                    notes.push("Git could not say afterwards which commit it is on.".into());
                    None
                }
            };
            (Some(start.name), commit)
        }
        None => (None, None),
    };
    notes.extend(kept_note);
    notes.extend(room_note);
    notes.extend(hook_note);
    if cfg.worktrees.packages {
        // Seconds for a large repository. Who needs them waits with
        // `shell::worktree::packages`, which also says why there are none.
        let (main, folder, cfg) = (main.clone(), folder.clone(), cfg.clone());
        tokio::spawn(async move {
            match packages::bring_held(&main, &folder, &cfg, clone_dir::clone, one_at_a_time).await
            {
                Ok(answer) => tracing::debug!(?answer, "a new worktree's packages"),
                Err(e) => tracing::warn!(error = %e.message, "a new worktree has no packages"),
            }
        });
    }
    Ok(CreateResponse {
        path: folder.to_string_lossy().into_owned(),
        folder: same_subfolder(&worktrees, cwd, &folder, &cfg),
        branch,
        created: true,
        base,
        commit,
        note: (!notes.is_empty()).then(|| notes.join(" ")),
        disk: bytes.map(|bytes| DiskUse { bytes, shared }),
    })
}

const HOOK_FAILED: &str = "The repository's post-checkout hook failed.";

/// The hook `git worktree add` runs, where git is not to do it: after
/// `--no-checkout`, and with a relative `core.hooksPath`. A note when it failed;
/// the files are there by then, so one that cannot even be started is no more.
pub(super) async fn post_checkout(
    folder: At<'_>,
    hooks: &Hooks,
    setup: Option<&Setup>,
) -> Option<String> {
    let hook = hooks.file("post-checkout")?;
    let none = "0".repeat(40);
    let head = git(folder, &["rev-parse", "HEAD"], QUICK).await;
    let ran = match &head {
        Ok(head) => {
            let args = [none.as_str(), head.line().unwrap_or(&none), "1"];
            run_hook(
                folder,
                &hook,
                hooks.relative(),
                &args,
                CHECKOUT_LIMIT,
                setup,
            )
            .await
        }
        Err(_) => return Some(HOOK_FAILED.into()),
    };
    let fine = ran.is_ok_and(|hook| hook.is_none_or(|out| out.ok()));
    (!fine).then(|| HOOK_FAILED.into())
}

/// The branch git lists for the worktree at `folder`. `None` when it lists none
/// there, or one without a branch.
async fn branch_at(repo: At<'_>, folder: &Path) -> Result<Option<String>, FsError> {
    let all = listed(repo).await?;
    Ok(all
        .into_iter()
        .find(|wt| wt.path == folder)
        .and_then(|wt| wt.branch))
}

/// The commit the new `branch` was made at, when nothing has moved it since: the
/// only one in its reflog. `None` also where git keeps no reflogs: nobody can
/// tell then whether it was moved, and a branch that stays is better than one
/// deleted by guess. And only a commit that `base` has too: should somebody
/// have made the branch anew in this very moment, no commit goes with it.
async fn made_at(repo: At<'_>, branch: &str, base: &str) -> Result<Option<String>, FsError> {
    let full = format!("refs/heads/{branch}");
    let args = ["rev-list", "--walk-reflogs", &full, "--"];
    let out = git(repo, &args, QUICK).await?;
    let mut commits = out.stdout.lines().filter(|_| out.ok());
    let (Some(only), None) = (commits.next(), commits.next()) else {
        return Ok(None);
    };
    let args = ["merge-base", "--is-ancestor", only, base];
    let on_base = git(repo, &args, QUICK).await?.yes()?;
    Ok(on_base.then(|| only.to_string()))
}

#[derive(Debug)]
pub(super) struct Added {
    /// The files came from a kept checkout, but for so many bytes.
    pub(super) shared: Option<u64>,
    pub(super) hook_note: Option<String>,
}

/// Takes back a branch that was just made, while nothing moved it.
async fn take_branch_back(repo: At<'_>, branch: &str, start: &Start) -> Result<(), FsError> {
    // A start given by name can have moved on until git read it.
    let moved = match start.rev == start.commit {
        true => None,
        false => match made_at(repo, branch, &start.rev).await? {
            Some(commit) => Some(commit),
            None => base::commit_of(repo, &start.rev).await?,
        },
    };
    if !drop_branch(repo, branch, &start.commit).await?
        && let Some(moved) = moved
    {
        drop_branch(repo, branch, &moved).await?;
    }
    Ok(())
}

/// Takes back a worktree this very call made. Its branch stays.
async fn take_back(repo: At<'_>, path: &str) -> Result<(), FsError> {
    let args = ["worktree", "remove", "--force", "--force", "--", path];
    let removed = git(repo, &args, CHECKOUT_LIMIT).await?;
    if removed.ok() {
        return Ok(());
    }
    let why = removed.stderr.trim();
    Err(FsError::new(
        LEFT,
        format!("{path} could not be taken back: {why}; remove that worktree first"),
    ))
}

/// Whether an ordinary checkout beside the others leaves enough free, by the
/// size of the one `cwd` is in.
async fn room_for_all(cwd: At<'_>, folder: &Path) -> Result<(), FsError> {
    if cwd.cfg.worktrees.keep_free_mb > 0 {
        let beside = folder.parent().unwrap_or(folder);
        disk::check(beside, disk::checkout_bytes(cwd).await, cwd.cfg)?;
    }
    Ok(())
}

/// `git worktree add`. On failure nothing is left behind: no folder, no entry
/// in git's list, no new branch. A `post-checkout` hook that failed is not a
/// failure, since every file is there by then; it comes back as a note.
pub(super) async fn add(
    cwd: At<'_>,
    repo: At<'_>,
    folder: &Path,
    branch: &str,
    start: Option<&Start>,
    cache: Option<&CheckoutCache>,
    setup: Option<&Setup>,
) -> Result<Added, FsError> {
    let path = folder.to_string_lossy();
    let what = match start {
        Some(start) => vec!["-b", branch, "--", &path, &start.rev],
        None => vec!["--", &path, branch],
    };
    let hooks = hooks_of(repo).await?;
    // The fetch can have taken minutes: whatever is there by now is somebody else's,
    // and a cancel from here on takes back what is there.
    if folder.symlink_metadata().is_ok() {
        return Err(FsError::new("S213", format!("{path} already exists")));
    }
    if setup.is_some_and(Setup::is_cancelled) {
        return Err(cancelled());
    }
    let add = [hooks.settings(), &["worktree", "add"]].concat();
    let worktree = At {
        dir: folder,
        ..repo
    };
    let is_cancelled = || setup.is_some_and(Setup::is_cancelled);
    let mut plain = [&add[..], &what[..]].concat();
    let mut refusal = None;
    if let Some(cache) = cache {
        let empty = [&add[..], &["--no-checkout"][..], &what[..]].concat();
        let made = git_for(repo, &empty, QUICK, setup, Some(folder)).await?;
        if made.ok() {
            if let Filled::Yes { own } = cache.fill(folder, repo.cfg).await
                && !is_cancelled()
            {
                let hook_note = post_checkout(worktree, &hooks, setup).await;
                // The hook can take minutes, and a cancel ends it.
                if !is_cancelled() {
                    return Ok(Added {
                        shared: Some(own),
                        hook_note,
                    });
                }
            }
            // The branch stays, so the plain checkout below only opens it.
            take_back(repo, &path).await?;
            // It was to take nothing, and now it takes all of it.
            if let Err(full) = room_for_all(cwd, folder).await {
                if let Some(start) = start {
                    take_branch_back(repo, branch, start).await?;
                }
                return Err(full);
            }
            plain = [&add[..], &["--", &path, branch][..]].concat();
            if is_cancelled() {
                // Its folder is gone, and the branch goes below.
                refusal = Some(Output::stopped("it was cancelled"));
            }
        } else {
            // A plain one is refused for the same reason, but would find the
            // branch this one made and take it for somebody else's.
            refusal = Some(made);
        }
    }
    let mut out = match refusal {
        Some(out) => out,
        None => git_for(repo, &plain, CHECKOUT_LIMIT, setup, Some(folder)).await?,
    };
    let ordinary = |hook_note| Added {
        shared: None,
        hook_note,
    };
    if out.ok() {
        if !hooks.relative() {
            return Ok(ordinary(None));
        }
        let hook_note = post_checkout(worktree, &hooks, setup).await;
        if !is_cancelled() {
            return Ok(ordinary(hook_note));
        }
        // The cancel ended the hook. The branch goes below.
        take_back(repo, &path).await?;
        out = Output::stopped("it was cancelled");
    }
    // Somebody else made the branch or the folder in this very moment: theirs
    // stays. A hook can print the same, and end with git's own exit code. But it
    // runs only when every file is there, which git says first, and on its own
    // stdout: a hook's goes to stderr.
    let whole = out.stdout.lines().any(|l| l.starts_with("HEAD is now at "));
    let by_git = !whole && matches!(out.code, Some(128 | 255));
    let taken = |what: &str| {
        let said = format!("fatal: {what} already exists");
        by_git && out.stderr.lines().any(|line| line == said)
    };
    let branch_taken = taken(&format!("a branch named '{branch}'"));
    let folder_taken = taken(&format!("'{path}'"));
    let detail = out.stderr.trim();
    if out.code.is_none() {
        // Stopped half-way. Git takes back only what it was still writing: not
        // a folder whose hook runs already. One that was gone when git ended is
        // somebody else's by now, and so is one git lists with another branch:
        // it can have come between our branch and git's look at the folder.
        let whose = match out.left {
            Left::Nothing => Some(false),
            Left::TheSame => match branch_at(repo, folder).await {
                Ok(Some(there)) => Some(there == branch),
                Ok(None) | Err(_) => None,
            },
            Left::Unclear => None,
        };
        // Nothing is deleted by guess.
        let Some(ours) = whose else {
            return Err(FsError::new(
                LEFT,
                format!("{detail}, but {path} is there, and nobody can say whose it is"),
            ));
        };
        if ours {
            let args = ["worktree", "remove", "--force", "--force", "--", &path];
            let removed = git(repo, &args, CHECKOUT_LIMIT).await;
            // Once git has removed ours, what is there is somebody else's. Said
            // before anything else is asked: git can fail at that too, and then
            // nobody would hear of the folder.
            if !removed.is_ok_and(|out| out.ok()) && folder.symlink_metadata().is_ok() {
                return Err(FsError::new(
                    LEFT,
                    format!(
                        "{detail}, but {path} could not be removed; look into it before you remove it by hand"
                    ),
                ));
            }
        }
    } else if !branch_taken && !folder_taken {
        match holder(repo, branch).await {
            // Git takes a worktree back itself when its checkout fails. One it
            // still lists is whole: only the hook after the checkout failed.
            Ok(Some(there)) if there == folder => {
                return Ok(ordinary(Some(HOOK_FAILED.into())));
            }
            Ok(_) => {}
            // The hook can have broken the repository's settings as well: then
            // git says nothing any more, and nothing can be taken back.
            Err(e) if folder.symlink_metadata().is_ok() => {
                let why = e.message;
                return Err(FsError::new(
                    LEFT,
                    format!(
                        "git worktree add failed. {path} is there, but could not be checked: {why}"
                    ),
                ));
            }
            Err(e) => return Err(e),
        }
    }
    // `-b` makes the branch before the folder. It goes only while nothing
    // has it checked out and it still is where it was made.
    if let Some(start) = start
        && !branch_taken
    {
        take_branch_back(repo, branch, start).await?;
    }
    Err(FsError::new(
        "S216",
        format!("git worktree add failed: {detail}"),
    ))
}

#[cfg(test)]
#[path = "create_tests.rs"]
mod tests;

#[cfg(all(test, unix))]
#[path = "create_hook_tests.rs"]
mod hook_tests;
