//! A folder of its own for a chat without a project.
//!
//! Such a chat used to work in the default folder, together with every other
//! chat without one: their files lay side by side, and none of them had
//! anything that could become a project. Its first message now makes it
//! `scratch/<date>-<first words>-<id>` in `default_filesystem_root`.
//!
//! Only where that is set: without it the default is the folder iii runs in,
//! which belongs to iii. And not inside a Git repository, whose changes every
//! one of these chats would show as its own. There, and when the folder can't
//! be made, a chat works in the default folder as before.
//!
//! The folder's name ends with what stands for the session, and that is how a
//! later message finds it: a client may have written the chat's metadata
//! without its folder, or the chat may have changed its harness. Nobody else
//! reads the name: `fs_scope` says whose the folder is ([`mark`]).

mod mark;

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::config::WorkerConfig;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::projects::{METADATA_KEY, NONE};
use crate::types::message::AgentMessage;
use crate::types::turn::{FS_SCOPE_KEY, FS_SCOPE_ROOT_KEY};

pub use mark::{mark_metadata, mark_turn, scope, settle};

/// The folder these folders lie in.
pub const FOLDER: &str = "scratch";
const MAX_WORDS: usize = 5;
const MAX_WORDS_CHARS: usize = 48;

/// How long the disk may take: a chat rather starts in the default folder than
/// waits for a network drive that sleeps.
const DISK: Duration = Duration::from_secs(5);

/// Whether this is a chat for a folder of its own: a person put it under "No
/// project". A chat that says nothing of a project (a schedule's, a
/// workflow's) shares the default folder, where the next one finds what it left.
fn wants_one(metadata: &Map<String, Value>) -> bool {
    let belongs_to_a_chat = ["parent_session_id", "side_chat_of", "side_chat_question"]
        .iter()
        .any(|key| metadata.contains_key(*key));
    let project = metadata.get(METADATA_KEY).and_then(Value::as_str);
    project == Some(NONE) && !belongs_to_a_chat
}

/// The folder a session's metadata names.
pub fn named_root(metadata: &Map<String, Value>) -> Option<&str> {
    let root = metadata
        .get(FS_SCOPE_KEY)?
        .get(FS_SCOPE_ROOT_KEY)?
        .as_str()?;
    Some(root).filter(|root| !root.is_empty())
}

/// Whether a folder was made here, told by its name alone
/// (`scratch/<date>-…-<id>`): no disk to wait for, and the same through a link,
/// after another default folder was set, and when a client wrote it back
/// without the mark. The default folder never is, whatever its name.
fn is_own(cfg: &WorkerConfig, folder: &str) -> bool {
    if cfg.resolved_default_filesystem_root().as_deref() == Some(folder) {
        return false;
    }
    let folder = Path::new(folder);
    let named = |path: Option<&Path>| path?.file_name()?.to_str().map(str::to_string);
    let Some(name) = named(Some(folder)) else {
        return false;
    };
    let Some((start, id)) = name.rsplit_once('-') else {
        return false;
    };
    let is_id = id.len() == 8 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    let is_date = start.as_bytes().get(..10).is_some_and(|date| {
        date.iter().enumerate().all(|(at, byte)| match at {
            4 | 7 => *byte == b'-',
            _ => byte.is_ascii_digit(),
        })
    });
    is_id && is_date && named(folder.parent()).as_deref() == Some(FOLDER)
}

/// The folder of a chat whose message names none: the one it has, or a new one
/// when nobody has written in it yet. `last` is where its last turn ran, if
/// that is known: it stays there. `None` for a chat that works in the default
/// folder, or in one somebody named.
pub async fn folder(
    deps: &Deps,
    cfg: &WorkerConfig,
    session_id: Option<&str>,
    metadata: Option<&Map<String, Value>>,
    last: Option<&str>,
    message: &AgentMessage,
) -> Result<Option<String>, HarnessError> {
    let Some(metadata) = metadata.filter(|metadata| wants_one(metadata)) else {
        return Ok(None);
    };
    // In a copy of a chat this is that chat's.
    if let Some(root) = named_root(metadata) {
        return Ok(is_own(cfg, root).then(|| root.to_string()));
    }
    if let Some(last) = last {
        return Ok(is_own(cfg, last).then(|| last.to_string()));
    }
    let first = match session_id {
        Some(id) => deps.session().await.is_unwritten(id).await?,
        None => true,
    };
    let start = first.then(|| name_start(message));
    Ok(find_or_make(cfg, session_id, start).await)
}

fn name_start(message: &AgentMessage) -> String {
    let parts = [day(AgentMessage::now_ms()), words(&text_of(message))];
    let parts: Vec<_> = parts.into_iter().filter(|part| !part.is_empty()).collect();
    parts.join("-")
}

/// The session's folder, made with a name that begins with `start` when there
/// is none; without `start` it is only looked for.
async fn find_or_make(
    cfg: &WorkerConfig,
    session_id: Option<&str>,
    start: Option<String>,
) -> Option<String> {
    cfg.default_filesystem_root.as_ref()?;
    let root = PathBuf::from(cfg.resolved_default_filesystem_root()?);
    let start = start.filter(|_| cfg.scratch_folders);
    let id = match session_id {
        Some(session_id) => short_id(session_id),
        None => short_id(&uuid::Uuid::new_v4().to_string()),
    };
    let within = root.clone();
    let wait = Wait::of(&id);
    let waited_for = wait.clone();
    let work = tokio::task::spawn_blocking(move || match start {
        Some(start) => make(&within, &start, &id, &waited_for),
        None => look_up(&within, &id),
    });
    let as_text = |folder: PathBuf| folder.to_string_lossy().into_owned();
    let error = match tokio::time::timeout(DISK, work).await {
        Ok(Ok(Ok(folder))) => return folder.map(as_text),
        Ok(Ok(Err(error))) => error.to_string(),
        Ok(Err(error)) => error.to_string(),
        Err(_) => format!("no answer in {} s", DISK.as_secs()),
    };
    // Whatever went wrong here, another message of the chat may still get a
    // folder made: the two agree, or its turn would move away from its files.
    if let Some(folder) = wait.give_up() {
        return Some(as_text(folder));
    }
    tracing::warn!(root = %root.display(), %error, "a chat without a project goes without its own folder");
    None
}

/// What the disk's work and the messages that wait for it agree on: either the
/// chat has its folder, or it has started without one. A folder that came
/// later would take the chat away from its files with the next message.
#[derive(Default)]
struct Wait {
    agreed: Mutex<Agreed>,
    /// Two first messages at once find one folder. Only this chat's: a drive
    /// that hangs holds up nobody else.
    turn: Mutex<()>,
}

#[derive(Default)]
enum Agreed {
    #[default]
    Open,
    Folder(PathBuf),
    None,
}

impl Wait {
    /// The one all messages of a chat share while any of them waits.
    fn of(id: &str) -> Arc<Self> {
        static WAITS: Mutex<BTreeMap<String, Weak<Wait>>> = Mutex::new(BTreeMap::new());
        let mut waits = WAITS.lock().unwrap_or_else(PoisonError::into_inner);
        waits.retain(|_, wait| wait.strong_count() > 0);
        if let Some(wait) = waits.get(id).and_then(Weak::upgrade) {
            return wait;
        }
        let wait = Arc::new(Self::default());
        waits.insert(id.to_string(), Arc::downgrade(&wait));
        wait
    }

    /// Never held while the disk works.
    fn agreed(&self) -> MutexGuard<'_, Agreed> {
        self.agreed.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The time is over, or the disk failed: the folder the chat has by now,
    /// else it has none.
    fn give_up(&self) -> Option<PathBuf> {
        let mut agreed = self.agreed();
        if let Agreed::Folder(folder) = &*agreed {
            return Some(folder.clone());
        }
        *agreed = Agreed::None;
        None
    }

    /// `folder` is there; an error when the chat has started without it.
    fn found(&self, folder: PathBuf) -> io::Result<PathBuf> {
        let mut agreed = self.agreed();
        if let Agreed::None = *agreed {
            return Err(Self::too_late());
        }
        *agreed = Agreed::Folder(folder.clone());
        Ok(folder)
    }

    /// `folder`, just made; taken away again when nobody waits for it.
    fn made(&self, folder: PathBuf) -> io::Result<PathBuf> {
        self.found(folder.clone())
            .inspect_err(|_| drop(std::fs::remove_dir(&folder)))
    }

    fn too_late() -> io::Error {
        io::Error::new(io::ErrorKind::TimedOut, "the chat has started without it")
    }
}

/// The folder made for `id` earlier, where one may be made.
fn look_up(root: &Path, id: &str) -> io::Result<Option<PathBuf>> {
    let folders = std::fs::canonicalize(root)?.join(FOLDER);
    match may_hold_them(&folders) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Ok(true) => find(&folders, id),
        other => other.map(|_| None),
    }
}

/// Whether chats may have their folders in `folders`: not through a link,
/// which leads to a place of somebody's own, and in no repository.
fn may_hold_them(folders: &Path) -> io::Result<bool> {
    Ok(std::fs::symlink_metadata(folders)?.is_dir() && !in_repository(folders))
}

/// The folder whose name ends with `id`.
fn find(folders: &Path, id: &str) -> io::Result<Option<PathBuf>> {
    let end = format!("-{id}");
    for entry in std::fs::read_dir(folders)? {
        let entry = entry?;
        if entry.file_name().to_string_lossy().ends_with(&end) && entry.file_type()?.is_dir() {
            return Ok(Some(entry.path()));
        }
    }
    Ok(None)
}

fn make(root: &Path, start: &str, id: &str, wait: &Wait) -> io::Result<Option<PathBuf>> {
    let _turn = wait.turn.lock().unwrap_or_else(PoisonError::into_inner);
    if let Agreed::None = *wait.agreed() {
        return Err(Wait::too_late());
    }
    // As the shell names it, so nobody has to correct it later.
    let root = std::fs::canonicalize(root)?;
    if in_repository(&root) {
        return Ok(None);
    }
    let folders = root.join(FOLDER);
    match std::fs::create_dir(&folders) {
        Err(error) if error.kind() != io::ErrorKind::AlreadyExists => return Err(error),
        _ => {}
    }
    if !may_hold_them(&folders)? {
        return Ok(None);
    }
    if let Some(folder) = find(&folders, id)? {
        return wait.found(folder).map(Some);
    }
    let folder = folders.join(format!("{start}-{id}"));
    std::fs::create_dir(&folder)?;
    wait.made(folder).map(Some)
}

fn in_repository(folder: &Path) -> bool {
    folder
        .ancestors()
        .any(|folder| folder.join(".git").exists())
}

/// Eight characters that stand for the session, whatever its id looks like.
fn short_id(session_id: &str) -> String {
    let hash = Sha256::digest(session_id.as_bytes());
    hash.iter()
        .take(4)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn text_of(message: &AgentMessage) -> String {
    let AgentMessage::User(user) = message else {
        return String::new();
    };
    crate::types::content::ContentBlock::join_text(&user.content)
}

/// The first words, as any program can take them in a path.
fn words(text: &str) -> String {
    let plain: String = text
        .chars()
        // `What's` is one word, and not `what` and `s`.
        .filter(|c| !matches!(c, '\'' | '‘' | '’'))
        .flat_map(char::to_lowercase)
        .map(plain)
        .collect();
    let words = plain
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .take(MAX_WORDS)
        .collect::<Vec<_>>()
        .join("-");
    // Only ASCII is left, so this cuts no character in half.
    words[..words.len().min(MAX_WORDS_CHARS)]
        .trim_end_matches('-')
        .to_string()
}

/// The letter under the accent; other scripts give no letter here.
fn plain(letter: char) -> char {
    match letter {
        'à'..='å' | 'ā' | 'ă' | 'ą' => 'a',
        'ç' | 'ć' | 'č' => 'c',
        'ď' | 'đ' => 'd',
        'è'..='ë' | 'ē' | 'ė' | 'ę' | 'ě' => 'e',
        'ğ' => 'g',
        'ì'..='ï' | 'ī' | 'į' | 'ı' => 'i',
        'ł' => 'l',
        'ñ' | 'ń' | 'ň' => 'n',
        'ò'..='ö' | 'ø' | 'ō' | 'ő' => 'o',
        'ř' => 'r',
        'ß' | 'ś' | 'š' | 'ş' | 'ș' => 's',
        'ť' | 'ţ' | 'ț' => 't',
        'ù'..='ü' | 'ū' | 'ů' | 'ű' => 'u',
        'ý' | 'ÿ' => 'y',
        'ź' | 'ż' | 'ž' => 'z',
        other => other,
    }
}

/// `2026-12-27`, in UTC (days to a date, after Howard Hinnant's
/// `civil_from_days`).
fn day(now_ms: i64) -> String {
    let days = now_ms.div_euclid(86_400_000) + 719_468;
    let era = days.div_euclid(146_097);
    let of_era = days.rem_euclid(146_097);
    let year = (of_era - of_era / 1_460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let shifted = (5 * of_year + 2) / 153;
    let day = of_year - (153 * shifted + 2) / 5 + 1;
    let month = if shifted < 10 {
        shifted + 3
    } else {
        shifted - 9
    };
    let year = year + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

#[cfg(test)]
#[path = "scratch_tests.rs"]
mod tests;
