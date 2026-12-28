//! `shell::workspace::icon`: the icon a project brings in its own repository.
//!
//! Where it looks first and in which order is T3 Code's
//! (`ProjectFaviconResolver.ts`), without its reading of JavaScript and of
//! `.icns`; where it looks after that is in [`wider`]. What counts as an icon
//! is in [`picture`]. An address on the internet is never asked, and nothing is
//! said about any other file.
//!
//! Copyright (c) 2026 T3 Tools Inc. MIT License, see `ide/NOTICE`.

mod picture;
mod templates;
mod wider;

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use base64::Engine as _;
use regex::Regex;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, watch};

use super::workspace::{canonical_workspace_dir, is_denylisted};
use crate::config::ShellConfig;

/// Names an icon usually has, the best first.
const ICONS: [&str; 24] = [
    "favicon.svg",
    "favicon.ico",
    "favicon.png",
    "public/favicon.svg",
    "public/favicon.ico",
    "public/favicon.png",
    "web/public/favicon.svg",
    "web/public/favicon.ico",
    "web/public/favicon.png",
    "app/favicon.ico",
    "app/favicon.png",
    "app/icon.svg",
    "app/icon.png",
    "app/icon.ico",
    "src/favicon.ico",
    "src/favicon.svg",
    "src/app/favicon.ico",
    "src/app/icon.svg",
    "src/app/icon.png",
    "assets/icon.svg",
    "assets/icon.png",
    "assets/logo.svg",
    "assets/logo.png",
    ".idea/icon.svg",
];
/// Pages that can name an icon with `<link rel="icon" href="…">`.
const PAGES: [&str; 4] = [
    "index.html",
    "public/index.html",
    "src/index.html",
    "web/index.html",
];
/// Often a framework's own icon, so only when the project names no other.
const LAST_ICONS: [&str; 5] = [
    "web/favicon.png",
    "static/favicon.svg",
    "static/favicon.ico",
    "static/favicon.png",
    "src/lib/assets/favicon.svg",
];
const MAX_ICON_BYTES: u64 = 256 * 1024;
/// A page names its icon in its head.
const PAGE_BYTES: u64 = 128 * 1024;
/// As many as a project can have.
const MAX_FOLDERS: usize = 20;
const FOLDER_LIMIT: Duration = Duration::from_secs(2);
/// For all folders of a project.
const LIMIT: Duration = Duration::from_secs(5);
const MAX_SEARCHES: usize = 8;
/// As many as Linux follows.
const MAX_LINKS: usize = 40;
const KEPT: Duration = Duration::from_secs(10 * 60);
const KEPT_WITHOUT: Duration = Duration::from_secs(60);
const MAX_KEPT: usize = 64;
/// So many names in one folder are looked at.
const MAX_ENTRIES: usize = 20_000;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct WorkspaceIconRequest {
    /// A project's folders, absolute. The first one that has an icon and
    /// answers in time wins.
    pub folders: Vec<String>,
    /// The version the caller has already.
    #[serde(default)]
    pub version: Option<String>,
}

/// All null when no folder has an icon.
#[derive(Debug, Default, Serialize, JsonSchema, PartialEq, Eq)]
pub struct WorkspaceIconResponse {
    /// Another picture has another one.
    pub version: Option<String>,
    /// The picture as a data URL; null when `version` is the caller's.
    pub data: Option<String>,
    /// The same for a dark theme, where the project has another one for it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dark: Option<String>,
    /// The icon's canonical path.
    pub path: Option<String>,
}

#[derive(Debug)]
struct Icon {
    version: String,
    data: String,
    dark: Option<String>,
    path: String,
}

/// A file that counts as an icon.
struct Picture {
    path: PathBuf,
    bytes: Vec<u8>,
    media_type: &'static str,
}

impl Picture {
    fn into_icon(self, dark: Option<Self>) -> Icon {
        let dark = dark.filter(|dark| dark.bytes != self.bytes);
        let mut digest = Sha256::new_with_prefix(&self.bytes);
        if let Some(dark) = &dark {
            digest.update(&dark.bytes);
        }
        let digest = digest.finalize();
        Icon {
            version: digest
                .iter()
                .take(8)
                .map(|byte| format!("{byte:02x}"))
                .collect(),
            data: self.data_url(),
            dark: dark.map(|dark| dark.data_url()),
            path: self.path.to_string_lossy().into_owned(),
        }
    }

    fn data_url(&self) -> String {
        let body = base64::engine::general_purpose::STANDARD.encode(&self.bytes);
        format!("data:{};base64,{body}", self.media_type)
    }
}

/// The time was over before anybody could say whether there is an icon.
#[derive(Debug, PartialEq, Eq)]
pub struct Slow;

type Found = Result<Option<Arc<Icon>>, Slow>;

/// What was found, and that nothing was, by folder.
pub struct IconCache {
    folders: Mutex<HashMap<String, Kept>>,
    /// The folders that are being searched. One that never answers (a network
    /// drive that is gone) holds one thread, however often it is asked for.
    searched: Mutex<HashSet<String>>,
    /// So many threads at most.
    places: Arc<Semaphore>,
    /// Told whenever a search ends.
    ended: watch::Sender<()>,
}

impl Default for IconCache {
    fn default() -> Self {
        Self {
            folders: Mutex::default(),
            searched: Mutex::default(),
            places: Arc::new(Semaphore::new(MAX_SEARCHES)),
            ended: watch::Sender::new(()),
        }
    }
}

struct Kept {
    icon: Option<Arc<Icon>>,
    until: Instant,
    /// What was denied then: with another list the folder is searched again.
    denied: Vec<PathBuf>,
}

/// A running search, over when it is dropped, however it ends.
struct Search {
    cache: Arc<IconCache>,
    folder: String,
    _place: OwnedSemaphorePermit,
}

impl Drop for Search {
    fn drop(&mut self) {
        lock(&self.cache.searched).remove(&self.folder);
        self.cache.ended.send_replace(());
    }
}

/// `shell::workspace::icon`. An error when no folder has an icon as far as it
/// is known, and one of them didn't answer: the caller keeps what it has.
pub async fn handle_icon(
    req: WorkspaceIconRequest,
    cfg: Arc<ShellConfig>,
    cache: Arc<IconCache>,
) -> Result<WorkspaceIconResponse, Slow> {
    let end = tokio::time::Instant::now() + LIMIT;
    let mut slow = false;
    for folder in req.folders.into_iter().take(MAX_FOLDERS) {
        match cache.icon_in(folder, &cfg, end).await {
            Ok(None) => {}
            Err(Slow) => slow = true,
            Ok(Some(icon)) => {
                let known = req.version.as_ref() == Some(&icon.version);
                return Ok(WorkspaceIconResponse {
                    version: Some(icon.version.clone()),
                    data: (!known).then(|| icon.data.clone()),
                    dark: icon.dark.clone().filter(|_| !known),
                    path: Some(icon.path.clone()),
                });
            }
        }
    }
    if slow {
        return Err(Slow);
    }
    Ok(WorkspaceIconResponse::default())
}

impl IconCache {
    async fn icon_in(
        self: &Arc<Self>,
        folder: String,
        cfg: &Arc<ShellConfig>,
        end: tokio::time::Instant,
    ) -> Found {
        let end = end.min(tokio::time::Instant::now() + FOLDER_LIMIT);
        let mut ended = self.ended.subscribe();
        loop {
            if let Some(icon) = self.kept(&folder, cfg, Instant::now()) {
                return Ok(icon);
            }
            if self.search(&folder, cfg)
                && tokio::time::timeout_at(end, ended.changed()).await.is_err()
            {
                return Err(Slow);
            }
        }
    }

    /// Starts a search, unless this folder is being searched already. False
    /// when one has just ended: there is an answer.
    fn search(self: &Arc<Self>, folder: &str, cfg: &Arc<ShellConfig>) -> bool {
        let mut searched = lock(&self.searched);
        if self.kept(folder, cfg, Instant::now()).is_some() {
            return false;
        }
        if !searched.insert(folder.to_string()) {
            return true;
        }
        drop(searched);
        let (cache, folder, cfg) = (self.clone(), folder.to_string(), cfg.clone());
        tokio::spawn(async move {
            // Whoever asked has given up by then: with every place taken by a disk
            // that doesn't answer, no searches pile up behind them.
            let place = cache.places.clone().acquire_owned();
            let Ok(place) = tokio::time::timeout(FOLDER_LIMIT, place).await else {
                lock(&cache.searched).remove(&folder);
                cache.ended.send_replace(());
                return;
            };
            let search = Search {
                cache,
                folder,
                _place: place.expect("never closed"),
            };
            // A thread of its own: one that never comes back holds up neither
            // the others' files nor the worker's end.
            let thread = std::thread::Builder::new().name("project-icon".into());
            let started = thread.spawn(move || {
                // The search looks at the clock between two files.
                let found = find_icon(&search.folder, &cfg, Instant::now() + FOLDER_LIMIT);
                if let Ok(icon) = found {
                    let folder = search.folder.clone();
                    let icon = icon.map(Arc::new);
                    search.cache.keep(folder, icon, &cfg, Instant::now());
                }
            });
            if let Err(error) = started {
                tracing::warn!(%error, "no thread to look for a project's icon");
            }
        });
        true
    }

    /// The outer `None`: nobody looked, or too long ago, or with another list
    /// of what is denied.
    fn kept(&self, folder: &str, cfg: &ShellConfig, now: Instant) -> Option<Option<Arc<Icon>>> {
        let folders = lock(&self.folders);
        let kept = folders.get(folder)?;
        let counts = kept.until > now && kept.denied == cfg.fs.denylist_paths;
        counts.then(|| kept.icon.clone())
    }

    fn keep(&self, folder: String, icon: Option<Arc<Icon>>, cfg: &ShellConfig, now: Instant) {
        let mut folders = lock(&self.folders);
        folders.retain(|_, kept| kept.until > now);
        if folders.len() >= MAX_KEPT {
            let first = folders.iter().min_by_key(|(_, kept)| kept.until);
            if let Some(first) = first.map(|(folder, _)| folder.clone()) {
                folders.remove(&first);
            }
        }
        let time = if icon.is_some() { KEPT } else { KEPT_WITHOUT };
        let until = now + time;
        let denied = cfg.fs.denylist_paths.clone();
        let kept = Kept {
            icon,
            until,
            denied,
        };
        folders.insert(folder, kept);
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn find_icon(folder: &str, cfg: &ShellConfig, deadline: Instant) -> Result<Option<Icon>, Slow> {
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
    let project = Project {
        root,
        cfg,
        deadline,
    };
    let icon = ICONS
        .iter()
        .find_map(|name| project.icon(name))
        .or_else(|| PAGES.iter().find_map(|page| project.icon_named_in(page)))
        .or_else(|| LAST_ICONS.iter().find_map(|name| project.icon(name)));
    let icon = match icon {
        Some(light) => {
            let dark = wider::dark_of(&project, &light);
            Some(light.into_icon(dark))
        }
        None => wider::find(&project)?,
    };
    if icon.is_none() && project.is_over() {
        return Err(Slow);
    }
    Ok(icon)
}

struct Project<'a> {
    /// Canonical, as every file is before it is compared with it.
    root: PathBuf,
    cfg: &'a ShellConfig,
    deadline: Instant,
}

impl Project<'_> {
    fn is_over(&self) -> bool {
        Instant::now() >= self.deadline
    }

    fn icon(&self, name: &str) -> Option<Picture> {
        let (path, bytes) = self.read(name, MAX_ICON_BYTES + 1)?;
        if bytes.len() as u64 > MAX_ICON_BYTES {
            return None;
        }
        let media_type = picture::media_type(&bytes)?;
        let picture = Picture {
            path,
            bytes,
            media_type,
        };
        let is_other = wider::is_banner(&picture) || templates::is_from_a_template(&picture.bytes);
        (!is_other).then_some(picture)
    }

    fn icon_named_in(&self, page: &str) -> Option<Picture> {
        let (_, bytes) = self.read(page, PAGE_BYTES)?;
        icon_links(&String::from_utf8_lossy(&bytes))
            .iter()
            .flat_map(|link| files_of(link, page))
            .find_map(|name| self.icon(&name))
    }

    /// Where `name` leads once every link is followed. The way there never
    /// leaves the project: looking at a place outside of it can already do
    /// something, such as asking for a network drive.
    fn inside(&self, name: &str) -> Option<PathBuf> {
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
    fn may_be(&self, path: &Path, opened: &std::fs::Metadata) -> bool {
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
    fn read(&self, name: &str, limit: u64) -> Option<(PathBuf, Vec<u8>)> {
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
    fn entries(&self, name: &str, limit: usize) -> Vec<(String, bool)> {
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
    fn name_of(&self, path: &Path) -> Option<String> {
        let name = path.strip_prefix(&self.root).ok()?.to_str()?;
        Some(name.replace(std::path::MAIN_SEPARATOR, "/"))
    }
}

/// The path can name a pipe or a link by now: this doesn't wait for the one, and
/// doesn't follow the other. What was opened is to be looked at.
fn open_itself(path: &Path) -> std::io::Result<std::fs::File> {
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
fn plain_steps(path: &str) -> Option<Vec<String>> {
    let elsewhere = path.starts_with('/') || path.contains([':', '\0']);
    if elsewhere || (path.contains('\\') && !cfg!(windows)) || path.starts_with('\\') {
        return None;
    }
    let steps = path.split(['/', '\\']);
    let steps = steps.filter(|step| !step.is_empty() && *step != ".");
    Some(steps.map(str::to_string).collect())
}

fn pattern(source: &str) -> Regex {
    Regex::new(source).expect("static pattern")
}

/// Up to its end, or the page's: a browser reads nothing in it.
static COMMENT: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?s)<!--(?:-?>|.*?--!?>|.*)"));
static LINK: LazyLock<Regex> =
    LazyLock::new(|| pattern(r#"(?i)<link\b((?:[^"'<>]|"[^"]*"|'[^']*')*)>"#));
static ATTRIBUTE: LazyLock<Regex> =
    LazyLock::new(|| pattern(r#"([^\s"'<>/=]+)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'>]+)))?"#));
/// `https:`, `data:` and `//host` name no file of the project.
static ADDRESS: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?i)^(?:[a-z][a-z0-9+.-]*:|//)"));

/// The paths of a page's `<link rel="icon">`, in its order.
fn icon_links(html: &str) -> Vec<String> {
    let html = COMMENT.replace_all(html, "");
    LINK.captures_iter(&html)
        .filter_map(|link| {
            let (mut rel, mut href) = (None, None);
            for attribute in ATTRIBUTE.captures_iter(link.get(1)?.as_str()) {
                let value = (2..=4).find_map(|group| attribute.get(group));
                let value = value.map_or("", |value| value.as_str());
                // Of two with one name the first counts.
                match attribute[1].to_ascii_lowercase().as_str() {
                    "rel" => rel = rel.or(Some(value)),
                    "href" => href = href.or(Some(value)),
                    _ => {}
                }
            }
            let is_icon = rel?
                .split_ascii_whitespace()
                .any(|word| word.eq_ignore_ascii_case("icon"));
            let href = href?.trim().replace("&amp;", "&");
            if !is_icon || ADDRESS.is_match(&href) {
                return None;
            }
            let path = href.split(['?', '#']).next()?;
            (!path.is_empty()).then(|| percent_decoded(path))
        })
        .collect()
}

/// Where the file behind a page's link can lie. A page in a subfolder can be
/// the root of what is served, with a `public` of its own.
fn files_of(link: &str, page: &str) -> Vec<String> {
    let path = link.strip_prefix('/').unwrap_or(link);
    let mut files = vec![format!("public/{path}"), path.to_string()];
    if let Some((folder, _)) = page.rsplit_once('/') {
        files.push(if link.starts_with('/') {
            format!("{folder}/public/{path}")
        } else {
            format!("{folder}/{path}")
        });
    }
    files
}

/// `my%20icon.svg` as the file is called. What isn't well written stays.
fn percent_decoded(path: &str) -> String {
    let mut bytes = Vec::with_capacity(path.len());
    let mut rest = path.as_bytes();
    while let Some((&byte, after)) = rest.split_first() {
        let digit = |at: usize| Some(char::from(*after.get(at)?).to_digit(16)? as u8);
        match (byte, digit(0), digit(1)) {
            (b'%', Some(high), Some(low)) => {
                bytes.push((high << 4) | low);
                rest = &after[2..];
            }
            _ => {
                bytes.push(byte);
                rest = after;
            }
        }
    }
    String::from_utf8(bytes).unwrap_or_else(|_| path.to_string())
}

#[cfg(test)]
mod tests;
