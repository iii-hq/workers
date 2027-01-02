//! The files of a person's message, for an ACP agent (D9). An agent reads a
//! file with its own tools, so each `file` and `image` block of the message
//! is fetched from session-manager and written to a folder of this turn's on
//! the engine's machine, `<cache>/iii/acp/uploads/<UTC yyyymmdd-hhmmss>-<8
//! hex>/<name>`, and the prompt names its path after the person's text. The
//! layout, the checks and the sweep are the tmux upload's
//! (`tmux/src/terminal/upload.rs`, copied here without its decoding and
//! naming): every folder 0700 and this user's, none followed through a
//! symbolic link, each file written whole to a temporary file first; uploads
//! older than 7 days, and the oldest past 1 GiB in all, go when a new one
//! is written. On Windows the folders are under `%LOCALAPPDATA%`, whose
//! access rules are the user's own: there is no mode or owner to check, and
//! a symbolic link or a junction on the way is still refused.
//!
//! The transcript keeps the message as it was sent: only the prompt changes.

use std::collections::HashMap;
use std::io::ErrorKind;
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine;
use iii_attachment_download::{
    GET_ATTACHMENT, Limit, NotSaved, Saved, TIMEOUT_MS, download, original_or_copy,
};
use iii_attachment_names::{self as names, Names, Reader};
use serde_json::{Value, json};

use crate::host::Host;

/// How long an upload is kept.
pub const KEEP_FOR: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// What the uploads may add up to; past it the oldest go. Room for five of
/// the largest attachments (200 MiB), so one does not push out the rest.
pub const BUDGET: u64 = 1024 * 1024 * 1024;

/// The text block the prompt lists the paths under.
pub const ATTACHED: &str = "Attached files:";

/// Uploads written this recently are never trimmed: a turn may still read
/// them.
pub const KEEP_RECENT: Duration = Duration::from_secs(24 * 60 * 60);

/// An upload folder a cut-short write left without its file goes after this.
const TEMP_KEEP: Duration = Duration::from_secs(60 * 60);

/// Temporary files are named this and 32 hex digits.
const TEMP_PREFIX: &str = ".upload-";

/// The folders under the user's cache folder, made and checked one by one.
const LEVELS: [&str; 3] = ["iii", "acp", "uploads"];

/// The longest file name kept, in bytes.
const MAX_NAME: usize = 200;

/// The largest saved picture that goes to the agent as an image block too: the
/// most one answer of session-manager carries.
const MAX_PICTURE: u64 = 47 * 1024 * 1024;

/// The cache folder of the user the worker runs as: `$XDG_CACHE_HOME` (when
/// absolute) or `$HOME/.cache` on Linux, `$HOME/Library/Caches` on macOS,
/// `%LOCALAPPDATA%` on Windows.
pub fn this_cache_folder() -> Option<PathBuf> {
    fn absolute(name: &str) -> Option<PathBuf> {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    }
    if cfg!(windows) {
        absolute("LOCALAPPDATA")
    } else if cfg!(target_os = "macos") {
        absolute("HOME").map(|home| home.join("Library/Caches"))
    } else {
        absolute("XDG_CACHE_HOME").or_else(|| absolute("HOME").map(|home| home.join(".cache")))
    }
}

/// The uploads folder under `cache`, made when missing and checked: what
/// the agent is told it may read (`additionalDirectories`). `None` when it
/// can't be used.
pub fn root(cache: &Path) -> Option<PathBuf> {
    match checked_folder(cache, true) {
        Ok(dir) => dir,
        Err(error) => {
            tracing::warn!(%error, "the folder for uploaded files can't be used");
            None
        }
    }
}

#[cfg(unix)]
fn uid() -> u32 {
    // SAFETY: getuid has no preconditions and cannot fail.
    unsafe { libc::getuid() }
}

/// Makes folders 0700 (on Unix; on Windows a folder takes its parent's
/// access rules).
fn folder_builder() -> std::fs::DirBuilder {
    #[allow(unused_mut)]
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    builder.mode(0o700);
    builder
}

/// One folder, 0700, never through a link.
fn make_folder(dir: &Path) -> Result<(), String> {
    match folder_builder().create(dir) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(error.to_string()),
    }
}

/// A folder of ours is this user's (Unix).
#[cfg(unix)]
fn is_mine(meta: &std::fs::Metadata) -> bool {
    meta.uid() == uid()
}

#[cfg(not(unix))]
fn is_mine(_meta: &std::fs::Metadata) -> bool {
    true
}

/// The cache folder is not one any user can change, unless sticky like
/// `/tmp` (Unix: on Windows the user's own profile's rules apply).
#[cfg(unix)]
fn check_cache(meta: &std::fs::Metadata) -> Result<(), String> {
    match meta.permissions().mode() & 0o1002 == 0o002 {
        true => Err("any user can change the cache folder".into()),
        false => Ok(()),
    }
}

#[cfg(not(unix))]
fn check_cache(_meta: &std::fs::Metadata) -> Result<(), String> {
    Ok(())
}

/// One level of ours is this user's and no other user can write to it; a
/// wider one is narrowed: the last to 0700, the others lose group and
/// other write (Unix).
#[cfg(unix)]
fn check_level(
    dir: &Path,
    meta: &std::fs::Metadata,
    level: &str,
    last: bool,
) -> Result<(), String> {
    if !is_mine(meta) {
        return Err(format!("{level} belongs to another user"));
    }
    let mode = meta.permissions().mode() & 0o7777;
    let wanted = if last { 0o700 } else { mode & !0o022 };
    if mode != wanted {
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(wanted))
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(not(unix))]
fn check_level(
    _dir: &Path,
    _meta: &std::fs::Metadata,
    _level: &str,
    _last: bool,
) -> Result<(), String> {
    Ok(())
}

/// `cache/iii/acp/uploads`, checked one level at a time: each is a real
/// folder (never a symbolic link) of this user that no other user can write
/// to; one of ours that is wider is narrowed (the last to 0700, the others
/// lose group and other write, as other iii programs share `cache/iii`).
/// With `create`, a missing level is made with 0700; without it, a missing
/// one is `None`. The cache folder itself only has to be a folder that not
/// every user can change, unless sticky like `/tmp`; with `create`, it is
/// made with 0700 when missing, with any missing folder above it (a fresh
/// `$XDG_CACHE_HOME`, say).
pub fn checked_folder(cache: &Path, create: bool) -> Result<Option<PathBuf>, String> {
    let meta = match std::fs::metadata(cache) {
        Ok(meta) => meta,
        Err(error) if error.kind() == ErrorKind::NotFound && create => {
            folder_builder()
                .recursive(true)
                .create(cache)
                .map_err(|e| e.to_string())?;
            std::fs::metadata(cache).map_err(|e| e.to_string())?
        }
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.to_string()),
    };
    if !meta.is_dir() {
        return Err("the cache folder is not a folder".into());
    }
    check_cache(&meta)?;
    let mut dir = cache.to_path_buf();
    for (index, level) in LEVELS.iter().enumerate() {
        dir.push(level);
        let last = index + 1 == LEVELS.len();
        let meta = match dir.symlink_metadata() {
            Ok(meta) => meta,
            Err(error) if error.kind() == ErrorKind::NotFound && create => {
                make_folder(&dir)?;
                dir.symlink_metadata().map_err(|e| e.to_string())?
            }
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.to_string()),
        };
        if meta.file_type().is_symlink() {
            return Err(format!("{level} is a symbolic link"));
        }
        if !meta.is_dir() {
            return Err(format!("{level} is not a folder"));
        }
        check_level(&dir, &meta, level, last)?;
    }
    Ok(Some(dir))
}

/// `(year, month, day)` of a day counted from 1970-01-01 (Howard Hinnant's
/// `civil_from_days`).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

/// An upload's own folder: `<UTC yyyymmdd-hhmmss>-<random>`.
pub fn folder_name(at: SystemTime, random: &str) -> String {
    let seconds = at
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_secs() as i64)
        .unwrap_or_default();
    let (year, month, day) = civil_from_days(seconds.div_euclid(86_400));
    let time = seconds.rem_euclid(86_400);
    format!(
        "{year:04}{month:02}{day:02}-{:02}{:02}{:02}-{random}",
        time / 3600,
        time % 3600 / 60,
        time % 60,
    )
}

/// A name [`folder_name`] gives, and so a folder a sweep may remove.
pub fn is_ours(name: &str) -> bool {
    let digits =
        |part: &str, len: usize| part.len() == len && part.bytes().all(|b| b.is_ascii_digit());
    let mut parts = name.split('-');
    let (Some(date), Some(time), Some(random), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    digits(date, 8)
        && digits(time, 6)
        && random.len() == 8
        && random
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// One of our upload folders as a sweep sees it.
struct Upload {
    path: PathBuf,
    modified: SystemTime,
    size: u64,
    /// It holds a file that isn't a temporary one: a write finished.
    complete: bool,
}

/// Our upload folders in `dir`: real folders of this user with a name
/// [`is_ours`].
fn uploads(dir: &Path) -> Vec<Upload> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            if !entry.file_name().to_str().is_some_and(is_ours) {
                return None;
            }
            // `DirEntry::metadata` doesn't follow a symlink.
            let meta = entry
                .metadata()
                .ok()
                .filter(|meta| meta.is_dir() && is_mine(meta))?;
            let mut size = 0;
            let mut complete = false;
            for file in std::fs::read_dir(entry.path()).ok()?.flatten() {
                let Ok(file_meta) = file.metadata() else {
                    continue;
                };
                if file_meta.is_file() {
                    size += file_meta.len();
                    let temp = file
                        .file_name()
                        .to_str()
                        .is_some_and(|name| name.starts_with(TEMP_PREFIX));
                    complete |= !temp;
                }
            }
            Some(Upload {
                path: entry.path(),
                modified: meta.modified().ok()?,
                size,
                complete,
            })
        })
        .collect()
}

/// Removes our uploads in `dir` older than `older_than`, and the folders a
/// cut-short write left without a file after an hour.
pub fn sweep(dir: &Path, older_than: Duration) -> usize {
    uploads(dir)
        .iter()
        .filter(|upload| {
            let age = upload.modified.elapsed().unwrap_or_default();
            let limit = if upload.complete {
                older_than
            } else {
                TEMP_KEEP
            };
            age > limit && std::fs::remove_dir_all(&upload.path).is_ok()
        })
        .count()
}

/// Removes our oldest uploads in `dir`, never `keep`, while they add up to
/// more than `budget` bytes. One written in the last [`KEEP_RECENT`] stays
/// too, though it counts: another session's turn may still be reading it,
/// so the folder may stay past the budget for a day.
pub fn trim(dir: &Path, budget: u64, keep: Option<&Path>) -> usize {
    let mut all = uploads(dir);
    let mut total: u64 = all.iter().map(|upload| upload.size).sum();
    all.sort_by(|a, b| (a.modified, &a.path).cmp(&(b.modified, &b.path)));
    let mut removed = 0;
    for upload in &all {
        if total <= budget {
            break;
        }
        let recent = upload.modified.elapsed().unwrap_or_default() < KEEP_RECENT;
        if recent || Some(upload.path.as_path()) == keep {
            continue;
        }
        if std::fs::remove_dir_all(&upload.path).is_ok() {
            total -= upload.size;
            removed += 1;
        }
    }
    removed
}

/// A file name safe to write in the folder: its last path segment, without
/// control characters, at most 200 bytes with its extension kept; `file`
/// when nothing is left, or for `.` and `..`. A name that starts with the
/// temporary files' `.upload-` loses its dot, so the sweep never takes a
/// written file for a cut-short one.
pub fn safe_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let clean: String = base.chars().filter(|c| !c.is_control()).collect();
    let clean = clean.trim();
    if clean.is_empty() || clean == "." || clean == ".." {
        return "file".into();
    }
    let clean = match clean.starts_with(TEMP_PREFIX) {
        true => &clean[1..],
        false => clean,
    };
    if clean.len() <= MAX_NAME {
        return clean.to_string();
    }
    let (stem, extension) = match clean.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && ext.len() <= 16 => (stem, Some(ext)),
        _ => (clean, None),
    };
    let room = MAX_NAME - extension.map_or(0, |e| e.len() + 1);
    let stem = &stem[..stem.floor_char_boundary(room)];
    match extension {
        Some(ext) => format!("{stem}.{ext}"),
        None => stem.to_string(),
    }
}

/// The `n`-th name for `name` in a folder that has it already: `a.png`,
/// `a (2).png`, `a (3).png`…
pub fn numbered(name: &str, n: u32) -> String {
    if n <= 1 {
        return name.to_string();
    }
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => format!("{stem} ({n}).{ext}"),
        _ => format!("{name} ({n})"),
    }
}

/// Links the written file `temp` in `folder` under `name`, or `name (2)`…
/// when that is taken. The path.
fn link_file(temp: &Path, folder: &Path, name: &str) -> std::io::Result<PathBuf> {
    for n in 1..=1000 {
        let path = folder.join(numbered(name, n));
        match std::fs::hard_link(temp, &path) {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(std::io::Error::new(
        ErrorKind::AlreadyExists,
        "no free name for the file",
    ))
}

/// This turn's upload folder, made on its first file.
pub struct Folder {
    cache: Option<PathBuf>,
    dir: Option<(PathBuf, PathBuf)>,
    /// Tests: every file finds the disk full.
    #[cfg(test)]
    full: bool,
}

impl Folder {
    /// Under the cache folder `cache` (the worker's user's when `None`).
    pub fn new(cache: Option<PathBuf>) -> Folder {
        Folder {
            cache,
            dir: None,
            #[cfg(test)]
            full: false,
        }
    }

    /// The uploads folder and this turn's folder in it, made now when
    /// missing; old uploads are swept first.
    fn ensure(&mut self) -> Result<&Path, NotSaved> {
        if self.dir.is_none() {
            let cache = match &self.cache {
                Some(cache) => cache.clone(),
                None => this_cache_folder().ok_or("this user has no cache folder".to_string())?,
            };
            let root = checked_folder(&cache, true)?.ok_or("no folder for uploads".to_string())?;
            sweep(&root, KEEP_FOR);
            for _ in 0..3 {
                let random = uuid::Uuid::new_v4().simple().to_string();
                let folder = root.join(folder_name(SystemTime::now(), &random[..8]));
                match folder_builder().create(&folder) {
                    Ok(()) => {
                        self.dir = Some((root, folder));
                        break;
                    }
                    Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
                    Err(error) => return Err(error.into()),
                }
            }
        }
        match &self.dir {
            Some((_, folder)) => Ok(folder),
            None => Err(NotSaved::Failed("no free folder name".into())),
        }
    }

    /// Writes `bytes` as `name` made safe; the file's absolute path.
    #[cfg(test)]
    async fn write(&mut self, name: &str, bytes: Vec<u8>) -> Result<PathBuf, NotSaved> {
        let saved = iii_attachment_download::save(self.temp()?, bytes).await?;
        self.keep(name, &saved)
    }

    /// Where a file of this turn is written, before [`Folder::keep`] names it.
    fn temp(&mut self) -> Result<PathBuf, NotSaved> {
        #[cfg(test)]
        if self.full {
            return Err(NotSaved::NoSpace);
        }
        let name = format!("{TEMP_PREFIX}{}", uuid::Uuid::new_v4().simple());
        Ok(self.ensure()?.join(name))
    }

    /// Names a file `name` made safe; its absolute path.
    fn keep(&mut self, name: &str, saved: &Saved) -> Result<PathBuf, NotSaved> {
        let folder = self.ensure()?;
        Ok(link_file(saved.path(), folder, &safe_name(name))?)
    }

    /// Writes `text` as a file `name`, for the agent to read; its absolute path.
    pub(crate) fn text(&mut self, name: &str, text: &str) -> std::io::Result<PathBuf> {
        let folder = self
            .ensure()
            .map_err(|_| std::io::Error::other("no folder"))?;
        let path = folder.join(safe_name(name));
        let mut file = std::fs::File::create_new(&path)?;
        std::io::Write::write_all(&mut file, text.as_bytes())?;
        Ok(path)
    }

    /// The oldest uploads go past the budget, never this turn's.
    pub fn trim(&self) {
        if let Some((root, folder)) = &self.dir {
            trim(root, BUDGET, Some(folder));
        }
    }
}

/// One file of the message: its name, and its path once written, or why
/// not.
#[derive(Debug, Clone, PartialEq)]
pub struct Sent {
    pub id: Option<String>,
    pub name: String,
    pub path: Option<PathBuf>,
    /// It is not there because the disk is full.
    pub no_space: bool,
}

impl Sent {
    /// Its line under [`ATTACHED`]; `names`: the message's, when its words
    /// hold them.
    fn line(&self, names: Option<&Names>) -> String {
        // The name is the person's: one line, as the file would be named.
        let name = names.map(|names| self.listed(names));
        let missing = name.clone().unwrap_or_else(|| safe_name(&self.name));
        match (&self.path, name) {
            (Some(path), Some(name)) => format!("{name}: {}", path.display()),
            (Some(path), None) => path.display().to_string(),
            (None, _) if self.no_space => format!(
                "{missing} (couldn't be saved: the disk of the computer the agent runs on is full)"
            ),
            (None, _) => format!("{missing} (couldn't be read)"),
        }
    }

    fn listed(&self, names: &Names) -> String {
        names.listed(self.id.as_deref(), &self.name)
    }
}

/// A person's message as an ACP prompt, its files written to this turn's
/// folder: the text blocks, then [`ATTACHED`] and one path per `file` or
/// `image` block, in block order, then, when the agent takes images, each
/// picture as an ACP `image` block.
///
/// Text that holds a file (`@attachment(id="…")`, which the apps show as its
/// name) has its name there. The list then has the files only the text names
/// too, and says which path each name is, and each of several pictures comes
/// behind its name.
pub struct Prompt<'a> {
    pub host: &'a dyn Host,
    pub session_id: &'a str,
    pub folder: Folder,
    /// The agent's `promptCapabilities.image`.
    pub images: bool,
}

impl Prompt<'_> {
    pub async fn build(mut self, message: &Value) -> Vec<Value> {
        let content = message.get("content").and_then(Value::as_array);
        let blocks: Vec<&Value> = content.into_iter().flatten().collect();
        let texts: Vec<&str> = blocks
            .iter()
            .filter(|b| b["type"] == "text")
            .filter_map(|b| b["text"].as_str())
            .collect();
        let files: Vec<&Value> = blocks
            .iter()
            .copied()
            .filter(|b| b["type"] == "file" || b["type"] == "image")
            .collect();
        let tokens: Vec<String> = texts.iter().flat_map(|t| names::mentioned(t)).collect();
        if files.is_empty() && tokens.is_empty() {
            return plain(&blocks, self.images);
        }
        // The apps send a picture as a `file` block and an `image` twin
        // with the same `attachment_id`: written and listed once, from the
        // stored original. The twin's bytes, which may be of a smaller copy,
        // are for when that can't be had, or no agent opens it (a HEIC).
        let twins: HashMap<&str, &str> = files
            .iter()
            .filter(|b| b["type"] == "image")
            .filter_map(|b| Some((b["attachment_id"].as_str()?, b["data"].as_str()?)))
            .filter(|(id, data)| !id.is_empty() && !data.is_empty())
            .collect();
        let original = |id: &str| {
            let mut stored = files.iter().filter(|b| b["type"] == "file");
            stored.find(|b| b["attachment_id"] == id).copied()
        };
        let named = !tokens.is_empty();
        let mut names = Names::new(Reader::Agent);
        let mut sent: Vec<Sent> = Vec::new();
        // Each with the place of its file in `sent`.
        let mut pictures = Vec::new();
        let mut unnamed = 0;
        let mut limit = Limit::new();
        for block in &files {
            let id = block["attachment_id"].as_str().filter(|id| !id.is_empty());
            let twin = id.and_then(|id| twins.get(id).copied());
            let known = sent
                .iter()
                .position(|s| id.is_some() && s.id.as_deref() == id);
            let at = known.unwrap_or(sent.len());
            if known.is_none() {
                let original = id.and_then(original);
                let stored = id.filter(|_| twin.is_none() || original.is_some());
                let block = original.unwrap_or(block);
                let file = self.block(block, stored, twin, named, &mut unnamed, &mut limit);
                let file = file.await;
                names.add(id, &file.name);
                sent.push(file);
            }
            if block["type"] == "image" && self.images {
                let mime = block["mime"].as_str().unwrap_or_default();
                let inline = block["data"].as_str().filter(|d| !d.is_empty());
                let stored = match (inline, id) {
                    (None, Some(id)) => {
                        let file = sent[at].path.as_ref();
                        self.stored_picture(id, file, &mut limit).await
                    }
                    _ => None,
                };
                if let Some(data) = inline.or(stored.as_deref()) {
                    let picture = json!({"type": "image", "mimeType": mime, "data": data});
                    pictures.push((at, picture));
                }
            }
        }
        for token in &tokens {
            // A block's file is written already, or could not be.
            if sent.iter().any(|s| s.id.as_ref() == Some(token)) {
                continue;
            }
            let saved = self.mentioned(token, &mut limit).await;
            // The person may write of the token itself.
            if saved == Err(NotSaved::Unknown) {
                continue;
            }
            let (name, saved) = match saved {
                Ok((name, path)) => (Some(name), Ok(path)),
                Err(why) => {
                    let known = limit.within(self.attachment(token)).await.flatten();
                    (known.as_ref().and_then(name_of), Err(why))
                }
            };
            // Without a name, the token stays as written.
            if let Some(name) = &name {
                names.add(Some(token), name);
            }
            sent.push(Sent {
                id: Some(token.clone()),
                name: name.unwrap_or("file".into()),
                no_space: saved == Err(NotSaved::NoSpace),
                path: saved.ok(),
            });
        }
        let mut prompt: Vec<Value> = Vec::new();
        for block in &blocks {
            if block["type"] != "text" {
                continue;
            }
            let Some(text) = block["text"].as_str() else {
                continue;
            };
            let text = names.in_text(text);
            if !text.is_empty() {
                prompt.push(json!({"type": "text", "text": text}));
            }
        }
        if !sent.is_empty() {
            let names = named.then_some(&names);
            let lines: Vec<String> = sent.iter().map(|s| s.line(names)).collect();
            let listing = format!("{ATTACHED}\n{}", lines.join("\n"));
            prompt.push(json!({"type": "text", "text": listing}));
        }
        self.folder.trim();
        let labels = named && pictures.len() > 1;
        for (at, picture) in pictures {
            if labels {
                let label = format!("{}:", sent[at].listed(&names));
                prompt.push(json!({"type": "text", "text": label}));
            }
            prompt.push(picture);
        }
        if prompt.is_empty() {
            prompt.push(json!({"type": "text", "text": ""}));
        }
        prompt
    }

    /// Writes one `file` or `image` block's file: `stored`, the attachment
    /// session-manager has, or the bytes of its `image` `twin`, as
    /// [`original_or_copy`] picks (`named`: the prompt has its name).
    async fn block(
        &mut self,
        block: &Value,
        stored: Option<&str>,
        twin: Option<&str>,
        named: bool,
        unnamed: &mut u32,
        limit: &mut Limit,
    ) -> Sent {
        let id = block["attachment_id"].as_str().filter(|id| !id.is_empty());
        let inline = block["data"].as_str().filter(|d| !d.is_empty()).or(twin);
        let stored = match stored {
            Some(id) => Some(self.download(id, limit).await),
            None => None,
        };
        let attachment = match (&stored, id) {
            (Some(Ok(saved)), _) => saved.attachment.clone(),
            // The message has the bytes: only the name is asked for.
            (None, Some(id)) => {
                let known = limit.within(self.attachment(id)).await;
                known.flatten().unwrap_or_default()
            }
            _ => Value::Null,
        };
        let name = match name_of(block).or_else(|| name_of(&attachment)) {
            Some(name) => name,
            None => {
                *unnamed += 1;
                let mime = block["mime"].as_str().unwrap_or_default();
                let ext = crate::media::Kind::from_mime(mime).map_or("bin", |k| k.extension());
                format!("image-{unnamed}.{ext}")
            }
        };
        let file = match named {
            true => &names::for_path(&name),
            false => &name,
        };
        let mut saved = stored
            .unwrap_or_else(|| Err(NotSaved::Failed("the message has no bytes of it".into())));
        if let Some(copy) = inline {
            let (name, mime) = (block["name"].as_str(), block["mime"].as_str());
            saved = original_or_copy(saved, name, mime, copy, || self.folder.temp()).await;
        }
        let written = saved.and_then(|saved| self.folder.keep(&saved.name_for(file), &saved));
        if let Err(error) = &written {
            tracing::warn!(session_id = %self.session_id, %error, "could not save an attached file for the agent");
        }
        Sent {
            id: id.map(str::to_string),
            name,
            no_space: written == Err(NotSaved::NoSpace),
            path: written.ok(),
        }
    }

    /// A picture as base64, for an `image` block that came without its bytes:
    /// `file`'s, or session-manager's when it could not be saved. `None` for
    /// one too large to go as that.
    async fn stored_picture(
        &self,
        id: &str,
        file: Option<&PathBuf>,
        limit: &mut Limit,
    ) -> Option<String> {
        if let Some(file) = file.cloned() {
            let read = tokio::task::spawn_blocking(move || picture(&file));
            return read.await.ok().flatten();
        }
        let payload = json!({"session_id": self.session_id, "attachment_id": id});
        let whole = self.host.call(GET_ATTACHMENT, payload, TIMEOUT_MS);
        match limit.within(whole).await?.ok()?.get_mut("data")?.take() {
            Value::String(data) => Some(data),
            _ => None,
        }
    }

    /// The file `id` that the text holds and the message has no block of: its
    /// name and its path.
    async fn mentioned(
        &mut self,
        id: &str,
        limit: &mut Limit,
    ) -> Result<(String, PathBuf), NotSaved> {
        let saved = self.download(id, limit).await.and_then(|saved| {
            let name = name_of(&saved.attachment).unwrap_or("file".into());
            let path = self.folder.keep(&names::for_path(&name), &saved)?;
            Ok((name, path))
        });
        saved.inspect_err(|error| {
            tracing::warn!(session_id = %self.session_id, attachment_id = %id, %error, "could not save a mentioned file for the agent");
        })
    }

    /// A stored attachment in this turn's folder, not named yet.
    async fn download(&mut self, id: &str, limit: &mut Limit) -> Result<Saved, NotSaved> {
        let host = self.host;
        let call = |payload| host.call(GET_ATTACHMENT, payload, TIMEOUT_MS);
        download(self.session_id, id, || self.folder.temp(), limit, call).await
    }

    /// What session-manager says of an attachment, without its bytes; `None`
    /// when it failed or the attachment is unknown.
    async fn attachment(&self, id: &str) -> Option<Value> {
        let payload =
            json!({"session_id": self.session_id, "attachment_id": id, "include_data": false});
        match self.host.call(GET_ATTACHMENT, payload, TIMEOUT_MS).await {
            Ok(mut answer) => answer.get_mut("attachment").map(Value::take),
            Err(error) => {
                tracing::warn!(session_id = %self.session_id, attachment_id = %id, %error, "could not fetch an attachment for the agent");
                None
            }
        }
    }
}

/// The name a block, or session-manager, gives a file.
fn name_of(file: &Value) -> Option<String> {
    let name = file["name"].as_str().filter(|n| !n.trim().is_empty());
    name.map(str::to_string)
}

/// A saved picture as base64; `None` for one too large for an `image` block.
fn picture(path: &Path) -> Option<String> {
    let size = std::fs::metadata(path).ok()?.len();
    let bytes = (size <= MAX_PICTURE).then(|| std::fs::read(path).ok())??;
    Some(base64::engine::general_purpose::STANDARD.encode(bytes))
}

/// The message carries a file: a block that is not text, or an
/// `@attachment` token the apps draw as a pill.
pub fn has_files(message: &Value) -> bool {
    let content = message.get("content").and_then(Value::as_array);
    content.into_iter().flatten().any(|block| {
        block["type"] != "text"
            || block["text"]
                .as_str()
                .is_some_and(|text| names::mentioned(text).next().is_some())
    })
}

/// A message with no file and no token: its text, and its images when the
/// agent takes images.
pub fn plain(blocks: &[&Value], images: bool) -> Vec<Value> {
    let out: Vec<Value> = blocks
        .iter()
        .filter_map(|block| match block.get("type")?.as_str()? {
            "text" => Some(json!({"type": "text", "text": block.get("text")?})),
            "image" if images => Some(json!({
                "type": "image",
                "mimeType": block.get("mime")?,
                "data": block.get("data")?,
            })),
            _ => None,
        })
        .collect();
    if out.is_empty() {
        vec![json!({"type": "text", "text": ""})]
    } else {
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::{FunctionDef, Handler, Registration};

    fn temp_dir() -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("iii-acp-upload-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[cfg(unix)]
    fn mode(path: &Path) -> u32 {
        std::fs::symlink_metadata(path)
            .unwrap()
            .permissions()
            .mode()
            & 0o777
    }

    fn age(path: &Path, by: Duration) {
        times_handle(path)
            .set_modified(SystemTime::now() - by)
            .unwrap();
    }

    /// A handle that can set `path`'s times, a folder's included.
    #[cfg(unix)]
    fn times_handle(path: &Path) -> std::fs::File {
        std::fs::File::open(path).unwrap()
    }

    /// Windows opens a folder only with backup semantics, and setting its
    /// times needs the right to write its attributes.
    #[cfg(windows)]
    fn times_handle(path: &Path) -> std::fs::File {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_WRITE_ATTRIBUTES: u32 = 0x0100;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        std::fs::OpenOptions::new()
            .access_mode(FILE_WRITE_ATTRIBUTES)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(path)
            .unwrap()
    }

    fn upload(dir: &Path, folder: &str, size: usize, older: Duration) -> PathBuf {
        let path = dir.join(folder);
        std::fs::create_dir_all(&path).unwrap();
        std::fs::write(path.join("f.bin"), vec![0u8; size]).unwrap();
        age(&path, older);
        path
    }

    #[test]
    fn names_lose_their_folders_and_control_characters_only() {
        for (name, safe) in [
            ("report.pdf", "report.pdf"),
            ("My Report (final).PDF", "My Report (final).PDF"),
            ("../../etc/passwd", "passwd"),
            ("C:\\Users\\u\\notes.md", "notes.md"),
            ("a\u{0}b\nc\u{7f}.txt", "abc.txt"),
            ("dir/", "file"),
            ("..", "file"),
            ("", "file"),
            ("  spaced  ", "spaced"),
            ("ação ✓.txt", "ação ✓.txt"),
            (".upload-notes.txt", "upload-notes.txt"),
            (".uploaded.txt", ".uploaded.txt"),
        ] {
            assert_eq!(safe_name(name), safe, "{name:?}");
        }
        let long = format!("{}.markdown", "é".repeat(150));
        let safe = safe_name(&long);
        assert!(safe.len() <= MAX_NAME, "{}", safe.len());
        assert!(safe.ends_with("é.markdown"), "{safe}");
    }

    #[test]
    fn a_clash_gets_a_number() {
        assert_eq!(numbered("a.png", 1), "a.png");
        assert_eq!(numbered("a.png", 2), "a (2).png");
        assert_eq!(numbered("archive.tar.gz", 3), "archive.tar (3).gz");
        assert_eq!(numbered("README", 2), "README (2)");
        assert_eq!(numbered(".env", 2), ".env (2)");
    }

    #[tokio::test]
    async fn a_turns_files_share_one_folder_of_this_users_alone() {
        let cache = temp_dir();
        let mut folder = Folder::new(Some(cache.clone()));
        let a = folder.write("notes.md", b"# hi".to_vec()).await.unwrap();
        let b = folder
            .write("sub/notes.md", b"# two".to_vec())
            .await
            .unwrap();
        let dir = cache.join("iii/acp/uploads");
        let turn = a.parent().unwrap();
        assert_eq!(turn.parent(), Some(dir.as_path()));
        assert!(is_ours(turn.file_name().unwrap().to_str().unwrap()));
        assert_eq!(a.file_name().unwrap(), "notes.md");
        assert_eq!(b, turn.join("notes (2).md"));
        assert_eq!(std::fs::read(&a).unwrap(), b"# hi");
        assert_eq!(std::fs::read(&b).unwrap(), b"# two");
        #[cfg(unix)]
        {
            assert_eq!((mode(&a), mode(turn), mode(&dir)), (0o600, 0o700, 0o700));
            assert_eq!(mode(&cache.join("iii/acp")), 0o700);
        }
        let left: Vec<_> = std::fs::read_dir(turn).unwrap().flatten().collect();
        assert_eq!(left.len(), 2, "no temporary file is left");
        std::fs::remove_dir_all(&cache).unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn no_folder_on_the_way_is_followed_through_a_link() {
        let cache = temp_dir();
        let elsewhere = temp_dir();
        std::fs::create_dir_all(cache.join("iii/acp")).unwrap();
        std::os::unix::fs::symlink(&elsewhere, cache.join("iii/acp/uploads")).unwrap();
        let mut folder = Folder::new(Some(cache.clone()));
        assert!(folder.write("a.txt", b"a".to_vec()).await.is_err());
        assert!(root(&cache).is_none());
        assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0);
        for dir in [cache, elsewhere] {
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[tokio::test]
    async fn a_new_upload_sweeps_week_old_ones_and_trims_past_the_budget() {
        let cache = temp_dir();
        let dir = cache.join("iii/acp/uploads");
        std::fs::create_dir_all(&dir).unwrap();
        let week = KEEP_FOR + Duration::from_secs(60);
        let old = upload(&dir, "20261001-120000-0a1b2c3d", 4, week);
        let new = upload(&dir, "20261110-120000-0a1b2c3d", 4, Duration::ZERO);
        let foreign = upload(&dir, "keep-me", 4, week);
        let mut folder = Folder::new(Some(cache.clone()));
        folder.write("x.txt", b"x".to_vec()).await.unwrap();
        assert!(!old.exists() && new.exists() && foreign.exists());

        let days = |n| KEEP_RECENT * n + Duration::from_secs(60);
        let oldest = upload(&dir, "20261101-000000-00000001", 40, days(3));
        let newest = upload(&dir, "20261103-000000-00000003", 40, days(2));
        let today = upload(
            &dir,
            "20261110-000000-00000004",
            40,
            Duration::from_secs(300),
        );
        // 3 × 40 + 4 + this turn's 1 byte past a 10-byte budget: the
        // oldest go, never one written in the last day (another session's
        // turn may be reading it), never this turn's, never someone else's.
        let (root, turn) = folder.dir.clone().unwrap();
        assert_eq!(trim(&root, 10, Some(&turn)), 2);
        assert!(!oldest.exists() && !newest.exists());
        assert!(today.exists() && new.exists() && turn.exists() && foreign.exists());
        std::fs::remove_dir_all(&cache).unwrap();
    }

    #[tokio::test]
    async fn a_file_named_like_a_temporary_one_is_kept_past_the_hour() {
        let cache = temp_dir();
        let mut folder = Folder::new(Some(cache.clone()));
        let path = folder
            .write(".upload-notes.txt", b"notes".to_vec())
            .await
            .unwrap();
        assert_eq!(path.file_name().unwrap(), "upload-notes.txt");
        let (root, turn) = folder.dir.clone().unwrap();
        age(&turn, TEMP_KEEP + Duration::from_secs(60));
        assert_eq!(sweep(&root, KEEP_FOR), 0);
        assert!(path.exists());
        std::fs::remove_dir_all(&cache).unwrap();
    }

    #[tokio::test]
    async fn missing_folders_above_the_cache_are_made() {
        let base = temp_dir();
        let cache = base.join("new-cache/acp");
        let mut folder = Folder::new(Some(cache.clone()));
        let path = folder.write("a.txt", b"a".to_vec()).await.unwrap();
        assert!(path.starts_with(cache.join("iii/acp/uploads")));
        #[cfg(unix)]
        assert_eq!(
            (mode(&base.join("new-cache")), mode(&cache)),
            (0o700, 0o700)
        );
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn a_file_the_disk_had_no_room_for_says_so() {
        let full = Sent {
            id: None,
            name: "clip\n.mp4".into(),
            path: None,
            no_space: true,
        };
        assert_eq!(
            full.line(None),
            "clip.mp4 (couldn't be saved: the disk of the computer the agent runs on is full)"
        );
    }

    #[test]
    fn a_picture_too_large_for_an_image_block_is_only_a_path() {
        let dir = temp_dir();
        let path = dir.join("scan.png");
        std::fs::write(&path, b"abc").unwrap();
        assert_eq!(picture(&path).as_deref(), Some("YWJj"));
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        file.set_len(MAX_PICTURE + 1).unwrap();
        assert_eq!(picture(&path), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn folders_carry_the_utc_time() {
        let at = UNIX_EPOCH + Duration::from_secs(1_794_241_008);
        assert_eq!(folder_name(at, "0a1b2c3d"), "20261109-161648-0a1b2c3d");
        assert!(is_ours("20261110-161648-0a1b2c3d"));
        assert!(!is_ours("20261110-161648-0A1B2C3D"));
        assert!(!is_ours("notes"));
    }

    /// A session-manager that has any attachment.
    struct Stored;

    #[async_trait::async_trait]
    impl Host for Stored {
        fn register(&self, _: &FunctionDef, _: Handler) -> Box<dyn Registration> {
            unreachable!()
        }

        async fn call(&self, _: &str, payload: Value, _: u64) -> Result<Value, String> {
            let data = (payload["include_data"] != false).then_some("YWJj");
            Ok(json!({"attachment": {"name": "chart.png", "size": 3}, "data": data}))
        }
    }

    #[tokio::test]
    async fn with_a_full_disk_a_mention_says_why_and_a_picture_still_goes() {
        let cache = temp_dir();
        let mut folder = Folder::new(Some(cache.clone()));
        folder.full = true;
        let prompt = Prompt {
            host: &Stored,
            session_id: "s1",
            folder,
            images: true,
        };
        let message = json!({"content": [
            {"type": "text", "text": "see @attachment(id=\"a1\")"},
            {"type": "image", "mime": "image/png", "data": "", "attachment_id": "a2", "name": "photo.png"},
        ]});
        let why = "couldn't be saved: the disk of the computer the agent runs on is full";
        assert_eq!(
            json!(prompt.build(&message).await),
            json!([
                {"type": "text", "text": "see chart.png"},
                {"type": "text", "text": format!("Attached files:\nphoto.png ({why})\nchart.png ({why})")},
                {"type": "image", "mimeType": "image/png", "data": "YWJj"},
            ])
        );
        std::fs::remove_dir_all(&cache).unwrap();
    }
}
