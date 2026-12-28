//! Where Antigravity keeps the database of a session.

use std::fs::Metadata;
use std::io;
use std::path::{Component, Path, PathBuf};
#[cfg(not(unix))]
use std::time::UNIX_EPOCH;

use crate::config::AgentEntry;

/// The folders in `~/.gemini` that `agy` is known to keep conversations in,
/// when its command names none.
const FOLDERS: [&str; 3] = ["antigravity-acp", "antigravity-cli", "antigravity"];

/// Which file it is, whatever its path.
pub(super) type Identity = (u64, u64);

/// Where a session's database can be.
#[derive(Clone)]
pub(super) struct Places {
    root: PathBuf,
    /// Below `root`.
    files: Vec<PathBuf>,
}

impl Places {
    pub(super) fn of(entry: &AgentEntry, session: &str) -> Option<Places> {
        let plain = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
        if session.is_empty() || !session.bytes().all(plain) {
            return None;
        }
        let named = argument(&entry.args, "--gemini-dir");
        let root = match named.or(entry.env.get("GEMINI_HOME").map(String::as_str)) {
            Some(root) => PathBuf::from(root),
            None => home(entry)?.join(".gemini"),
        };
        let folders = match argument(&entry.args, "--app-data-dir") {
            Some(folder) => vec![folder],
            None => FOLDERS.to_vec(),
        };
        let below = |folder: &&str| {
            let mut parts = Path::new(folder).components();
            parts.all(|part| matches!(part, Component::Normal(_)))
        };
        if !root.is_absolute() || !folders.iter().all(below) {
            return None;
        }
        let file = format!("{session}.db");
        let files = folders
            .iter()
            .map(|folder| Path::new(folder).join("conversations").join(&file))
            .collect();
        Some(Places { root, files })
    }

    /// The session's one database; none when there is none yet. An error when
    /// that can't be told: two of them, or a link on the way.
    pub(super) fn find(&self) -> io::Result<Option<(PathBuf, Identity)>> {
        let root = self.root.canonicalize()?;
        let mut found = None;
        for file in &self.files {
            if let Some(file) = own_file(&root, file)?
                && found.replace(file).is_some()
            {
                return Err(io::Error::other("two databases of one session"));
            }
        }
        Ok(found)
    }
}

/// Whether the session of the database `file` ever had sub-agents, swarm
/// workers or messages of theirs, which can wake it after its answer. True
/// when that can't be told.
pub(super) fn has_others(file: &Path) -> bool {
    let folder = file.parent().and_then(Path::parent);
    let (Some(folder), Some(session)) = (folder, file.file_stem()) else {
        return true;
    };
    let own = folder.join("brain").join(session).join(".system_generated");
    let holds = |name: &str| match std::fs::read_dir(own.join(name)) {
        Ok(mut entries) => entries.next().is_some(),
        Err(error) => error.kind() != io::ErrorKind::NotFound,
    };
    ["messages", "subagents", "swarm"].into_iter().any(holds)
}

/// The file `below` `root`, unless it isn't there. A link could lead to
/// another session's, so one on the way is an error.
fn own_file(root: &Path, below: &Path) -> io::Result<Option<(PathBuf, Identity)>> {
    let mut path = root.to_path_buf();
    let mut last = None;
    for part in below {
        path.push(part);
        let info = match path.symlink_metadata() {
            Ok(info) => info,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        if info.is_symlink() {
            return Err(io::Error::other("a link"));
        }
        last = Some(info);
    }
    match last {
        Some(info) if info.is_file() => Ok(Some((path, identity(&info)))),
        _ => Err(io::Error::other("not a file")),
    }
}

#[cfg(unix)]
fn identity(info: &Metadata) -> Identity {
    use std::os::unix::fs::MetadataExt;
    (info.dev(), info.ino())
}

/// Two files of one path differ in when they were made.
#[cfg(not(unix))]
fn identity(info: &Metadata) -> Identity {
    let made = info.created().ok();
    let made = made.and_then(|made| made.duration_since(UNIX_EPOCH).ok());
    (0, made.map_or(0, |made| made.as_nanos() as u64))
}

/// The value of the argument `name`: `--name value` or `--name=value`.
fn argument<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.strip_prefix(name) {
            Some("") => return args.next().map(String::as_str),
            Some(rest) if rest.starts_with('=') => return Some(&rest[1..]),
            _ => {}
        }
    }
    None
}

/// The home folder the agent runs with.
fn home(entry: &AgentEntry) -> Option<PathBuf> {
    let name = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    let own = entry.env.get(name).cloned();
    own.or_else(|| std::env::var(name).ok()).map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_folder_is_the_one_the_command_names() {
        let home = tempfile::tempdir().unwrap();
        let of = |args: &[&str]| {
            let raw = json!({"agents": {"agy": {"command": "agy", "args": args,
                "env": {"GEMINI_HOME": home.path()}}}});
            let raw = crate::config::RawConfig::from_value(&raw);
            Places::of(&crate::config::parse(&raw).agents["agy"], "a-session")
        };
        let below = |folder: &str| {
            let conversations = Path::new(folder).join("conversations");
            conversations.join("a-session.db")
        };
        let places = of(&["acp"]).unwrap();
        assert_eq!(places.root, home.path());
        assert_eq!(places.files, FOLDERS.map(below));
        let root = std::env::temp_dir();
        let named = format!("--gemini-dir={}", root.display());
        let places = of(&["acp", &named, "--app-data-dir", "mine"]).unwrap();
        assert_eq!(places.root, root);
        assert_eq!(places.files, [below("mine")]);
        // One that leads out of it, or that depends on where the agent runs.
        assert!(of(&["acp", "--app-data-dir", "../mine"]).is_none());
        assert!(of(&["acp", "--gemini-dir", "here"]).is_none());
    }
}
