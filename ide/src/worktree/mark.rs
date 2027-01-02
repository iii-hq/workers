//! The note `shell::worktree::create` leaves on a worktree it made. It is a
//! file in git's own folder for that worktree (`<repo>/.git/worktrees/<id>`),
//! so git deletes it together with the worktree. Only a worktree that has one
//! of this very worker's is ever removed here.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::SystemTime;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::fast_checkout::digest;
use super::git::{At, QUICK, git};
use super::list::real;
use crate::fs::error::FsError;

pub const FILE: &str = "iii-worktree.json";
/// See [`reserve`].
pub const RESERVE: &str = "iii-reserve";

#[derive(Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Mark {
    /// The branch the worktree was made for.
    pub branch: String,
    /// The commit that branch was made at. `None` for a branch that was there
    /// before, which is somebody else's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<String>,
    /// Whose it is, see [`owner`]. A mark without one counts as somebody
    /// else's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    owner: Option<String>,
    /// The remotes it was made with, by name: a digest of each one's address,
    /// which can hold a password.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub remotes: BTreeMap<String, String>,
}

impl Mark {
    pub fn new(branch: String, start: Option<String>, remotes: BTreeMap<String, String>) -> Self {
        Self {
            branch,
            start,
            remotes,
            owner: Some(owner().to_string()),
        }
    }
}

/// This worker's installation, by its data folder: another engine on the same
/// computer does not know which worktrees the chats of this one use, and the
/// other way round. A digest, as a path can hold a person's name.
fn owner() -> &'static str {
    static OWNER: LazyLock<String> = LazyLock::new(|| {
        let data = real(&iii_worker_paths::resolve_path("data/shell"));
        digest([data.as_os_str().as_encoded_bytes()])
    });
    &OWNER
}

pub struct Marked {
    /// Git's own folder for the worktree.
    pub admin: PathBuf,
    pub mark: Mark,
}

/// The repository's own folder, which all its worktrees share.
pub async fn common_dir(repo: At<'_>) -> Result<PathBuf, FsError> {
    ask(repo, "--git-common-dir").await
}

async fn admin_dir(worktree: At<'_>) -> Result<PathBuf, FsError> {
    ask(worktree, "--git-dir").await
}

async fn ask(at: At<'_>, which: &str) -> Result<PathBuf, FsError> {
    let args = ["rev-parse", "--path-format=absolute", which];
    let out = git(at, &args, QUICK).await?;
    let dir = out.line().map(PathBuf::from);
    dir.ok_or_else(|| out.failure())
}

/// A worktree that could not be marked is a good one all the same: it only is
/// never removed by itself.
pub async fn write(worktree: At<'_>, mark: &Mark) {
    if let Err(error) = try_write(worktree, mark).await {
        let error = error.message;
        tracing::warn!(%error, "a new worktree could not be marked; it stays until it is removed by hand");
    }
}

async fn try_write(worktree: At<'_>, mark: &Mark) -> Result<(), FsError> {
    let admin = admin_dir(worktree).await?;
    let file = admin.join(FILE);
    let text = serde_json::to_vec(mark).map_err(|e| FsError::new("S216", e.to_string()))?;
    write_new(&file, &text).map_err(|e| FsError::from_io(&file.to_string_lossy(), e))?;
    reserve(&admin);
    Ok(())
}

/// Only where nothing is yet, not even a link: that could lead anywhere. Whole
/// or not at all.
fn write_new(file: &Path, bytes: &[u8]) -> io::Result<()> {
    let written = fs::File::create_new(file)?.write_all(bytes);
    written.inspect_err(|_| {
        let _ = fs::remove_file(file);
    })
}

/// Its branch has another name now, and is still this worker's.
pub fn renamed(marked: &Marked, branch: &str) {
    let mark = Mark {
        branch: branch.into(),
        start: marked.mark.start.clone(),
        owner: marked.mark.owner.clone(),
        remotes: marked.mark.remotes.clone(),
    };
    let file = marked.admin.join(FILE);
    let new = marked.admin.join("iii-worktree.new");
    let _ = fs::remove_file(&new);
    // In one step: there is always one that can be read.
    let written = serde_json::to_vec(&mark)
        .map_err(io::Error::from)
        .and_then(|text| write_new(&new, &text))
        .and_then(|()| fs::rename(&new, &file));
    if let Err(error) = written {
        tracing::warn!(%error, "a branch's new name could not be noted; the branch stays when its worktree goes");
    }
}

/// Some space on the worktree's own disk, beside its mark. Its removal has to
/// write two small files first, and gives this up for them when the disk is
/// full: that is when a removal is wanted most.
pub fn reserve(admin: &Path) {
    // 16 KiB that no disk can press together.
    let bytes = (0..1024).flat_map(|_| uuid::Uuid::new_v4().into_bytes());
    let _ = write_new(&admin.join(RESERVE), &bytes.collect::<Vec<u8>>());
}

/// See `shell::worktree::free`.
const FREED: &str = "iii-freed.json";

/// What a worktree gave back that a build makes again.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
pub struct FreedNote {
    /// In milliseconds since 1970.
    pub at: u64,
    pub bytes: u64,
}

pub fn note_freed(admin: &Path, bytes: u64) {
    let file = admin.join(FREED);
    let note = FreedNote {
        at: crate::jobs::now_ms(),
        bytes,
    };
    let _ = fs::remove_file(&file);
    let _ = serde_json::to_vec(&note).map(|note| write_new(&file, &note));
}

pub fn freed(admin: &Path) -> Option<FreedNote> {
    serde_json::from_slice(&fs::read(admin.join(FREED)).ok()?).ok()
}

/// Whether there was a reserve to give up.
pub fn give_up_reserve(admin: &Path) -> bool {
    fs::remove_file(admin.join(RESERVE)).is_ok()
}

/// Somebody got this worktree again, which counts as a use of it.
pub async fn touch(worktree: At<'_>) {
    if let Ok(admin) = admin_dir(worktree).await
        && let Ok(file) = fs::File::options().write(true).open(admin.join(FILE))
    {
        let _ = file.set_modified(SystemTime::now());
        reserve(&admin);
    }
}

/// Git's own folders for the worktrees of a repository.
pub struct Marks(Vec<(PathBuf, PathBuf)>);

impl Marks {
    pub fn read(common: &Path) -> Self {
        let entries = common.join("worktrees").read_dir();
        let admins = entries.into_iter().flatten().flatten();
        let served = admins.filter_map(|entry| {
            let admin = entry.path();
            let text = fs::read_to_string(admin.join("gitdir")).ok()?;
            // Relative to `admin` with `worktree.useRelativePaths`.
            let dot_git = admin.join(text.trim_end_matches(['\n', '\r']));
            Some((real(dot_git.parent()?), admin))
        });
        Self(served.collect())
    }

    /// Git's own folder for the worktree at `folder` (as [`real`] gives it), also
    /// when that folder is gone. `None` when git has two entries for it.
    fn admin_of(&self, folder: &Path) -> Option<&PathBuf> {
        let mut admins = self.0.iter().filter(|(served, _)| served == folder);
        match (admins.next(), admins.next()) {
            (Some((_, admin)), None) => Some(admin),
            _ => None,
        }
    }

    /// The mark of the worktree at `folder`, which [`Self::admin_of`] finds.
    /// `None` without a readable one, and for one of another worker's.
    pub fn of(&self, folder: &Path) -> Option<Marked> {
        let admin = self.admin_of(folder)?.clone();
        let text = fs::read(admin.join(FILE)).ok()?;
        let mark: Mark = serde_json::from_slice(&text).ok()?;
        (mark.owner.as_deref() == Some(owner())).then_some(Marked { admin, mark })
    }
}

/// [`Marks::admin_of`] for one worktree, read now.
pub fn admin_of(common: &Path, folder: &Path) -> Option<PathBuf> {
    Marks::read(common).admin_of(folder).cloned()
}

/// [`Marks::of`] for one worktree, read now.
pub fn of(common: &Path, folder: &Path) -> Option<Marked> {
    Marks::read(common).of(folder)
}
