//! `shell::workspace::icon`: the icon a project brings in its own repository.
//!
//! The one the project's own file names comes first (`super::project_file`).
//! Where it looks next and in which order is T3 Code's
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
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use base64::Engine as _;
use regex::Regex;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, watch};

use super::project_file::icon_named_in_the_file;
use super::project_folder::{FOLDER_LIMIT, LIMIT, MAX_FOLDERS, Project, Slow};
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
const MAX_SEARCHES: usize = 8;
const KEPT: Duration = Duration::from_secs(10 * 60);
const KEPT_WITHOUT: Duration = Duration::from_secs(60);
const MAX_KEPT: usize = 64;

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
    let Some(project) = Project::open(folder, cfg, deadline)? else {
        return Ok(None);
    };
    let icon = icon_named_in_the_file(&project)
        .and_then(|name| project.icon(&name))
        .or_else(|| ICONS.iter().find_map(|name| project.icon(name)))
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

pub(super) fn is_icon(project: &Project, name: &str) -> bool {
    project.icon(name).is_some()
}

/// What an icon is, beside how a file is read.
impl Project<'_> {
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
        let [served, beside] = [
            format!("{folder}/public/{path}"),
            format!("{folder}/{path}"),
        ];
        // The likelier one first: `/` is what is served, and `/src/a.svg` is a
        // file of the page's own folder, as Vite has it.
        files.extend(match link.starts_with('/') {
            true => [served, beside],
            false => [beside, served],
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
