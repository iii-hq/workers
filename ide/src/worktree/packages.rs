//! `shell::worktree::packages`: a new worktree gets the packages pnpm already
//! installed in the main checkout, copy-on-write. Both copies share their data
//! on disk until one of them changes, and nothing is run.
//!
//! Only when they are the ones the worktree's own `pnpm-lock.yaml` asks for.
//! Everything else is left to an ordinary install, and the answer says why.

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::clone_dir::{self, Staging};
use super::create::allowed;
use super::disk;
use super::git::{At, QUICK, hold, look};
use super::list::{cannot, real};
use super::named::{Named, named};
use super::packages_fit::{Fit, INSTALLED, MODULES, Stop, fitting, is_folder, leave};
use super::packages_place::{missing, move_in};
use crate::config::ShellConfig;
use crate::fs::error::FsError;

pub const PACKAGES_FN_ID: &str = "shell::worktree::packages";

/// pnpm touches these while it installs.
const TOUCHED: [&str; 5] = [
    MODULES,
    "node_modules/.pnpm",
    INSTALLED,
    "node_modules/.modules.yaml",
    WORKSPACE_STATE,
];
const WORKSPACE_STATE: &str = "node_modules/.pnpm-workspace-state-v1.json";
/// A start script has a few lines.
const LARGEST_SCRIPT: u64 = 8 * 1024 * 1024;
/// What tools keep in `node_modules` about one checkout's own files.
const CACHES: [&str; 3] = [".cache", ".vite", ".vite-temp"];

// NOT `deny_unknown_fields`: the engine injects `_caller_worker_id`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct PackagesRequest {
    /// Any folder inside the worktree.
    pub path: String,
    /// Wait for a copy already under way without starting one.
    #[serde(default)]
    pub wait_only: bool,
}

#[derive(Debug, Serialize, JsonSchema, PartialEq, Eq)]
pub struct PackagesResponse {
    /// The worktree has a `node_modules`: copied now, or there before.
    pub ready: bool,
    /// How many `node_modules` folders this call copied.
    pub copied: usize,
    /// Why packages are missing, in one sentence.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// Copies one file or folder without copying its data.
type Copy = fn(&Path, &Path) -> io::Result<()>;

/// Waits when `create` is still copying them.
pub async fn packages(
    req: PackagesRequest,
    cfg: Arc<ShellConfig>,
) -> Result<PackagesResponse, FsError> {
    let Named { folder, main, all } = named(&req.path, &cfg).await?;
    let inside = all
        .iter()
        .filter(|wt| folder.starts_with(&wt.path) || wt.path == Path::new(&req.path));
    let Some(worktree) = inside.max_by_key(|wt| wt.path.components().count()) else {
        return Err(cannot(format!("{} is not in a checkout", folder.display())));
    };
    if main == worktree.path {
        return Err(cannot(format!(
            "{} is the main checkout, where packages are copied from",
            main.display()
        )));
    }
    if req.wait_only {
        allowed(&worktree.path, &cfg)?;
        let _held = hold(&real(&worktree.path)).await;
        let ready = is_folder(&worktree.path.join(MODULES));
        return Ok(PackagesResponse {
            ready,
            copied: 0,
            note: (!ready).then(|| "This worktree has no node_modules folder.".into()),
        });
    }
    bring(&main, &worktree.path, &cfg, clone_dir::clone).await
}

/// Gives `worktree` the packages of `main`, a checkout of the same repository.
pub(super) async fn bring(
    main: &Path,
    worktree: &Path,
    cfg: &ShellConfig,
    copy: Copy,
) -> Result<PackagesResponse, FsError> {
    let held = hold(&real(worktree)).await;
    bring_held(main, worktree, cfg, copy, held).await
}

/// Creation hands its lock straight to the copy. A removal must not
/// slip in before the background task has had a chance to start.
pub(super) async fn bring_held(
    main: &Path,
    worktree: &Path,
    cfg: &ShellConfig,
    copy: Copy,
    one_at_a_time: tokio::sync::OwnedMutexGuard<()>,
) -> Result<PackagesResponse, FsError> {
    for folder in [main, worktree] {
        allowed(folder, cfg)?;
    }
    if worktree.join(MODULES).symlink_metadata().is_ok() {
        let ready = is_folder(&worktree.join(MODULES));
        return Ok(PackagesResponse {
            ready,
            copied: 0,
            note: (!ready).then(|| "node_modules in this worktree is not a folder.".into()),
        });
    }
    let at = At { dir: worktree, cfg };
    let out = look(at, &["rev-parse", "--absolute-git-dir"], QUICK).await?;
    // On the worktree's disk as a rule, never seen by git there, and gone with
    // the worktree should the worker be stopped half-way.
    let aside = PathBuf::from(out.line().ok_or_else(|| out.failure())?);

    let (from, to) = (main.to_path_buf(), worktree.to_path_buf());
    let fit = off_thread(move || fitting(&from, &to)).await?;
    let result = match fit {
        Ok(fit) => {
            if let Some(why) = denied(main, worktree, &fit.folders, cfg)? {
                leave(why)
            } else if disk::is_short(worktree, cfg) {
                leave("Less of the disk is free than worktrees.keep_free_mb wants to keep free.")
            } else if ignored(at, &fit.folders).await? {
                let shared = is_shared(at).await?;
                let (from, to) = (main.to_path_buf(), worktree.to_path_buf());
                off_thread(move || {
                    // Until it is done, also when nobody waits for it any more.
                    let _one_at_a_time = one_at_a_time;
                    place(&from, &to, &aside, shared, &fit, copy)
                })
                .await?
            } else {
                leave("Git does not ignore node_modules in this repository.")
            }
        }
        Err(stop) => Err(stop),
    };
    let (copied, note) = match result {
        Ok(copied) => (copied, None),
        Err(Stop::Leave(why)) => (0, Some(why)),
        Err(Stop::Partly(copied, why)) => (copied, Some(why)),
        Err(Stop::Failed(e)) => {
            let text = format!("the packages could not be copied: {e}");
            return Err(FsError::new("S216", text));
        }
    };
    Ok(PackagesResponse {
        ready: note.is_none(),
        copied,
        note,
    })
}

/// What a worker that was stopped half-way left. Nobody else puts such a
/// folder there, and the worktree is held.
fn clear(aside: &Path) -> io::Result<()> {
    for entry in fs::read_dir(aside)? {
        let entry = entry?;
        if entry.file_name().to_string_lossy().starts_with(".staging-") {
            fs::remove_dir_all(entry.path())?;
        }
    }
    Ok(())
}

/// It always runs to its end, so nothing is left half-placed when the caller
/// goes away.
async fn off_thread<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, FsError> {
    let done = tokio::task::spawn_blocking(work).await;
    done.map_err(|e| FsError::new("S216", format!("copying the packages stopped: {e}")))
}

/// Why `fs.denylist_paths` or `fs.host_roots` keeps the packages where they are:
/// a folder they are in or would go to, or one inside of them.
fn denied(
    main: &Path,
    worktree: &Path,
    folders: &[PathBuf],
    cfg: &ShellConfig,
) -> Result<Option<String>, FsError> {
    let (_, never) =
        crate::exec::policy::jail_inputs(cfg).map_err(|e| FsError::new("S216", e.message))?;
    let is_denied = |folder: &PathBuf| {
        let from = main.join(folder).join(MODULES);
        allowed(&from, cfg).is_err()
            || allowed(&worktree.join(folder), cfg).is_err()
            || never.iter().any(|path| path.starts_with(&from))
    };
    let folder = folders.iter().find(|folder| is_denied(folder));
    Ok(folder.map(|folder| {
        let place = folder.join(MODULES);
        format!("The worker's settings keep it out of {}.", place.display())
    }))
}

/// Whether git leaves all of them out: otherwise a chat would commit them.
async fn ignored(worktree: At<'_>, folders: &[PathBuf]) -> Result<bool, FsError> {
    // With a slash at the end, as a rule for folders only does not match a
    // name that is not there yet.
    let paths: Vec<String> = folders
        .iter()
        .map(|folder| format!("{}/", folder.join(MODULES).display()))
        .collect();
    let mut args = vec!["check-ignore", "--"];
    args.extend(paths.iter().map(String::as_str));
    let out = look(worktree, &args, QUICK).await?;
    // One line for each that is ignored: git puts quotes around odd names.
    Ok(out.yes()? && out.stdout.lines().count() == paths.len())
}

/// Whether the person lets others write in this repository's git folder.
async fn is_shared(worktree: At<'_>) -> Result<bool, FsError> {
    let out = look(
        worktree,
        &["config", "--get", "core.sharedRepository"],
        QUICK,
    )
    .await?;
    let own = ["umask", "false", "no", "off", "0"];
    Ok(out.yes()? && !own.contains(&out.stdout.trim()))
}

/// pnpm writes the checkout's path between double quotes into its start
/// scripts, and into JSON. A branch gives the worktree its name, and only
/// letters, digits and these mean nothing special there.
fn fits_into_scripts(worktree: &Path) -> bool {
    let plain = |c: char| c.is_alphanumeric() || "/._-+@=, ".contains(c);
    worktree
        .to_str()
        .is_some_and(|path| path.chars().all(plain))
}

/// Copies every folder's `node_modules` aside, makes it the worktree's own and
/// then puts them in place, the top one last.
fn place(
    main: &Path,
    worktree: &Path,
    aside: &Path,
    shared: bool,
    fit: &Fit,
    copy: Copy,
) -> Result<usize, Stop> {
    if !fits_into_scripts(worktree) {
        return leave("The worktree's path has a character that start scripts cannot hold.");
    }
    let folders = missing(worktree, aside, fit)?;
    if !clone_dir::same_volume(aside, worktree) {
        return leave("The worktree is on another disk than the repository.");
    }
    let _ = clear(aside);
    let share = |from: &Path, to: &Path| match copy(from, to) {
        Err(e) if is_unsupported(&e) => leave("This disk cannot share the packages."),
        done => Ok(done?),
    };
    // One small file tells it at once.
    let probe = Staging::new(aside)?;
    share(&main.join(INSTALLED), &probe.0.join("try"))?;
    drop(probe);
    if !shared {
        only_owner_writes(aside)?;
    }
    let staging = Staging::new(aside)?;
    let before = times(main);
    let mut staged = Vec::new();
    for (number, folder) in folders.iter().enumerate() {
        let (inside, copied) = (folder.join(MODULES), staging.0.join(number.to_string()));
        share(&main.join(&inside), &copied)?;
        // The copy of a link still leads to the packages themselves, which
        // `make_own` would change.
        if !is_folder(&copied) {
            return leave(format!(
                "{} in the main checkout is a link.",
                inside.display()
            ));
        }
        make_own(&copied, &inside, main, worktree)?;
        staged.push((copied, folder.clone()));
    }
    // The second look also finds a folder of the worktree that became a link.
    if times(main) != before || fitting(main, worktree)? != *fit {
        return leave("The packages or their settings were changed while they were copied.");
    }
    move_in(worktree, aside, &staging.0, fit, &staged)?;
    Ok(staged.len())
}

/// What a disk, or two of them, answer that cannot share data between files, or
/// cannot move one without replacing another.
pub(super) fn is_unsupported(e: &io::Error) -> bool {
    #[cfg(unix)]
    let codes = [
        libc::ENOSYS,
        libc::EOPNOTSUPP,
        libc::ENOTSUP,
        libc::EXDEV,
        libc::ENOTTY,
        libc::EINVAL,
    ];
    #[cfg(not(unix))]
    let codes = [];
    let code = e.raw_os_error();
    e.kind() == io::ErrorKind::Unsupported || code.is_some_and(|code| codes.contains(&code))
}

/// Turns a copy of `main`'s folder `inside` into `worktree`'s: without what
/// tools kept about the other checkout, and with its own path where pnpm wrote
/// one. A link that leads out of the repository stops it.
fn make_own(copied: &Path, inside: &Path, main: &Path, worktree: &Path) -> Result<(), Stop> {
    let mut entries = walkdir::WalkDir::new(copied).into_iter();
    while let Some(entry) = entries.next() {
        let entry = entry.map_err(io::Error::from)?;
        if entry.file_type().is_dir() {
            writable(entry.path())?;
        }
        if entry.depth() == 0 {
            continue;
        }
        let below = entry.path().strip_prefix(copied).unwrap_or(entry.path());
        let place = inside.join(below);
        let within = place.parent().and_then(Path::file_name);
        let kind = entry.file_type();
        if kind.is_symlink() {
            let target = fs::read_link(entry.path())?;
            if !stays_inside(&place, &target) {
                return leave(format!(
                    "{} in the main checkout is a link that leads out of the repository.",
                    place.display()
                ));
            }
        } else if kind.is_dir() {
            let cache = CACHES.iter().any(|name| entry.file_name() == *name);
            if cache && within == Some(OsStr::new(MODULES)) {
                fs::remove_dir_all(entry.path())?;
                entries.skip_current_dir();
            }
        } else if !kind.is_file() {
            return leave(format!(
                "{} in the main checkout is neither a file nor a folder.",
                place.display()
            ));
        } else if place == Path::new(WORKSPACE_STATE) {
            // With it pnpm 11 takes the packages for installed in this very
            // checkout, and its next install runs none of the repository's scripts.
            fs::remove_file(entry.path())?;
        } else if within == Some(OsStr::new(".bin")) {
            if entry.metadata().map_err(io::Error::from)?.len() > LARGEST_SCRIPT {
                return leave(format!("{} is too large to look into.", place.display()));
            }
            let text = fs::read(entry.path())?;
            if let Some(own) = with_path(&text, main, worktree) {
                fs::write(entry.path(), own)?;
            }
        }
    }
    Ok(())
}

/// Until they are moved, the finished folders lie in here. Git makes it with the
/// person's umask, which can let their group write without anybody wanting it.
fn only_owner_writes(folder: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = folder.metadata()?.permissions().mode();
        if mode & 0o022 != 0 {
            fs::set_permissions(folder, fs::Permissions::from_mode(mode & !0o022))?;
        }
    }
    #[cfg(not(unix))]
    let _ = folder;
    Ok(())
}

/// Nobody could move or delete a folder that is read-only.
fn writable(folder: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = folder.metadata()?.permissions().mode();
        if mode & 0o700 != 0o700 {
            fs::set_permissions(folder, fs::Permissions::from_mode(mode | 0o700))?;
        }
    }
    #[cfg(not(unix))]
    let _ = folder;
    Ok(())
}

/// Whether the link at `place`, a path below the checkout, stays below it. It
/// has to go up first and then down, as pnpm's do: what it goes through could
/// be a link too.
fn stays_inside(place: &Path, target: &Path) -> bool {
    let (mut depth, mut down) = (place.components().count() - 1, false);
    for part in target.components() {
        match part {
            Component::Normal(_) => down = true,
            Component::CurDir => {}
            Component::ParentDir if depth > 0 && !down => depth -= 1,
            _ => return false,
        }
    }
    true
}

/// `text` with the folder `to` wherever it names the folder `from`. `None`
/// when it names it nowhere.
fn with_path(text: &[u8], from: &Path, to: &Path) -> Option<Vec<u8>> {
    let from = from.as_os_str().as_encoded_bytes();
    let to = to.as_os_str().as_encoded_bytes();
    let of_a_name = |b: &u8| b.is_ascii_alphanumeric() || b"._-".contains(b) || *b >= 0x80;
    let mut own = Vec::with_capacity(text.len());
    let (mut rest, mut found) = (0, false);
    while let Some(byte) = text.get(rest) {
        let before = rest.checked_sub(1).and_then(|i| text.get(i));
        let after = text.get(rest + from.len());
        // `/a/repo` is neither in `/b/a/repo` nor in `/a/repo.other`.
        if text[rest..].starts_with(from)
            && !before.is_some_and(|b| of_a_name(b) || *b == b'/')
            && !after.is_some_and(of_a_name)
        {
            own.extend_from_slice(to);
            rest += from.len();
            found = true;
        } else {
            own.push(*byte);
            rest += 1;
        }
    }
    found.then_some(own)
}

fn times(main: &Path) -> Vec<Option<SystemTime>> {
    let time = |name| fs::metadata(main.join(name)).and_then(|meta| meta.modified());
    TOUCHED.iter().map(|name| time(name).ok()).collect()
}

#[cfg(all(test, unix))]
#[path = "packages_tests.rs"]
mod tests;
