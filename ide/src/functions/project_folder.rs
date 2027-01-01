//! A project's folder, for the functions that read a few files of a repository
//! nobody has looked at yet: only ordinary files inside it, none the operator
//! denies, so many bytes, and only until a deadline.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::workspace::{canonical_workspace_dir, is_denylisted};
use crate::config::ShellConfig;

/// As many as a project can have.
pub(super) const MAX_FOLDERS: usize = 20;
pub(super) const FOLDER_LIMIT: Duration = Duration::from_secs(2);
/// For all folders of a project.
pub(super) const LIMIT: Duration = Duration::from_secs(5);
/// As many as Linux follows.
const MAX_LINKS: usize = 40;
/// So many names in one folder are looked at.
const MAX_ENTRIES: usize = 20_000;

/// The time was over before anybody could say what is there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slow;

pub(super) struct Project<'a> {
    /// Canonical, as every file is before it is compared with it.
    pub(super) root: PathBuf,
    pub(super) cfg: &'a ShellConfig,
    pub(super) deadline: Instant,
}

impl<'a> Project<'a> {
    /// None for what is no folder, or a denied one.
    pub(super) fn open(
        folder: &str,
        cfg: &'a ShellConfig,
        deadline: Instant,
    ) -> Result<Option<Self>, Slow> {
        if !Path::new(folder).is_absolute() {
            return Ok(None);
        }
        let Ok(root) = canonical_workspace_dir(folder, cfg) else {
            // A disk that gives up late says nothing of the folder.
            return match Instant::now() >= deadline {
                true => Err(Slow),
                false => Ok(None),
            };
        };
        Ok(Some(Self {
            root,
            cfg,
            deadline,
        }))
    }

    pub(super) fn is_over(&self) -> bool {
        Instant::now() >= self.deadline
    }

    /// Where `name` leads once every link is followed. The way there never
    /// leaves the project: looking at a place outside of it can already do
    /// something, such as asking for a network drive.
    pub(super) fn inside(&self, name: &str) -> Option<PathBuf> {
        let mut path = self.root.clone();
        let mut ahead = plain_steps(name)?;
        ahead.reverse();
        let mut links = 0;
        while let Some(step) = ahead.pop() {
            if step == ".." {
                if path == self.root {
                    return None;
                }
                path.pop();
                continue;
            }
            let next = path.join(&step);
            if !std::fs::symlink_metadata(&next).ok()?.is_symlink() {
                path = next;
                continue;
            }
            links += 1;
            if links > MAX_LINKS {
                return None;
            }
            let target = std::fs::read_link(&next).ok()?;
            let rest = match target.strip_prefix(&self.root) {
                Ok(rest) => {
                    path = self.root.clone();
                    rest
                }
                Err(_) if target.is_relative() => &target,
                Err(_) => return None,
            };
            let mut steps = plain_steps(rest.to_str()?)?;
            steps.reverse();
            ahead.extend(steps);
        }
        Some(path)
    }

    /// Whether what was opened is a file that may be read. A folder on the way
    /// can have become a link since `path` was looked at.
    #[cfg(unix)]
    pub(super) fn may_be(&self, path: &Path, opened: &std::fs::Metadata) -> bool {
        use std::os::unix::fs::MetadataExt as _;
        let Ok(real) = std::fs::canonicalize(path) else {
            return false;
        };
        let now = std::fs::symlink_metadata(&real);
        real.starts_with(&self.root)
            && !is_denylisted(&real, self.cfg)
            && now.is_ok_and(|now| (now.dev(), now.ino()) == (opened.dev(), opened.ino()))
    }

    /// Windows doesn't tell which file an open one is.
    #[cfg(not(unix))]
    fn may_be(&self, _: &Path, _: &std::fs::Metadata) -> bool {
        true
    }

    /// The first `limit` bytes of an ordinary file inside the project.
    pub(super) fn read(&self, name: &str, limit: u64) -> Option<(PathBuf, Vec<u8>)> {
        if self.is_over() {
            return None;
        }
        let path = self.inside(name)?;
        if is_denylisted(&path, self.cfg) {
            return None;
        }
        // Asked before opening, as opening a device can do something.
        if !std::fs::symlink_metadata(&path).ok()?.is_file() {
            return None;
        }
        let file = open_itself(&path).ok()?;
        let opened = file.metadata().ok()?;
        if !opened.is_file() || !self.may_be(&path, &opened) {
            return None;
        }
        let mut bytes = Vec::new();
        file.take(limit).read_to_end(&mut bytes).ok()?;
        Some((path, bytes))
    }

    /// The files and folders in a folder of the project, by name, and which are
    /// folders. Links and anything else are left out, and so is what comes
    /// after the first `limit`.
    pub(super) fn entries(&self, name: &str, limit: usize) -> Vec<(String, bool)> {
        let folder = self
            .inside(name)
            .filter(|path| !self.is_over() && !is_denylisted(path, self.cfg));
        let Some(Ok(folder)) = folder.map(std::fs::read_dir) else {
            return Vec::new();
        };
        let mut entries: Vec<(String, bool)> = folder
            // Before they are in order, so the same project has the same ones.
            .take(MAX_ENTRIES)
            .filter_map(|entry| {
                let entry = entry.ok()?;
                let kind = entry.file_type().ok()?;
                let name = entry.file_name().into_string().ok()?;
                (kind.is_dir() || kind.is_file()).then_some((name, kind.is_dir()))
            })
            .collect();
        entries.sort();
        entries.truncate(limit);
        entries
    }

    /// What a file inside the project is called there, with `/` everywhere.
    pub(super) fn name_of(&self, path: &Path) -> Option<String> {
        let name = path.strip_prefix(&self.root).ok()?.to_str()?;
        Some(name.replace(std::path::MAIN_SEPARATOR, "/"))
    }
}

/// The path can name a pipe or a link by now: this doesn't wait for the one, and
/// doesn't follow the other. What was opened is to be looked at.
pub(super) fn open_itself(path: &Path) -> std::io::Result<std::fs::File> {
    let mut open = std::fs::OpenOptions::new();
    open.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        open.custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        // FILE_FLAG_OPEN_REPARSE_POINT: a link itself, which is no file.
        open.custom_flags(0x0020_0000);
    }
    open.open(path)
}

/// The steps of a relative path. None for one that can lead anywhere else by
/// itself: from the top, or by what only Windows reads as a drive or a server.
pub(super) fn plain_steps(path: &str) -> Option<Vec<String>> {
    let elsewhere = path.starts_with('/') || path.contains([':', '\0']);
    if elsewhere || (path.contains('\\') && !cfg!(windows)) || path.starts_with('\\') {
        return None;
    }
    let steps = path.split(['/', '\\']);
    let steps = steps.filter(|step| !step.is_empty() && *step != ".");
    Some(steps.map(str::to_string).collect())
}
