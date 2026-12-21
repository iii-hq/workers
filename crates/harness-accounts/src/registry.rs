//! A family's accounts on disk: `<root>/accounts.json` (who they are and
//! which one is the default), one folder per account `<root>/<id>`, and
//! `<root>/provisional.json` (the accounts made for a sign-in that is not
//! done, D108). The built-in account, `default`, keeps its sign-in in the
//! CLI's own folder, which nothing here ever deletes.
//!
//! Two engines on one computer share these files: a change is made under
//! `accounts.lock`, on what the file says then, and renamed into place. What
//! signs an account in or takes it away holds `<id>.signing-in` meanwhile, so
//! another process does neither. The lock files stay when their account goes:
//! a deleted one could be held by two.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{File, OpenOptions, TryLockError};
use std::io::{ErrorKind, Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::group::Group;
use crate::now_ms;
use crate::wire::Refusal;

/// The built-in account's id (D102).
pub const DEFAULT: &str = "default";
/// What the wire calls "the default account, whichever it is".
pub const GLOBAL: &str = "global";
/// The colours an account can have, in the order a new one takes them.
pub const COLORS: [&str; 5] = ["blue", "green", "violet", "orange", "pink"];
const ID_MAX: usize = 32;
const NAME_MAX: usize = 40;
/// How long a change waits for another process's.
const LOCK_WAIT: Duration = Duration::from_secs(2);

/// `$<var>`, else the user's data folder's `iii/<name>`: where a family's
/// accounts live (`codex-accounts`, `III_CODEX_ACCOUNTS_DIR`). `None` for a
/// user with no home folder.
pub fn data_root(name: &str, var: &str) -> Option<PathBuf> {
    let set = |var: &str| {
        std::env::var_os(var)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    set(var).or_else(|| {
        let data = set("XDG_DATA_HOME").or_else(|| {
            if cfg!(windows) {
                set("LOCALAPPDATA")
            } else {
                set("HOME").map(|home| home.join(".local/share"))
            }
        })?;
        Some(data.join("iii").join(name))
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Entry {
    pub id: String,
    pub name: String,
    pub color: String,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub created_at_ms: u64,
    /// What a later version wrote, kept.
    #[serde(flatten)]
    more: Map<String, Value>,
}

fn is_zero(at: &u64) -> bool {
    *at == 0
}

/// One of the list's rows: an account, or what this version can't read (or a
/// hand edit broke), which is written back as it was.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
enum Row {
    Account(Entry),
    Other(Value),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Book {
    #[serde(default = "first_version")]
    version: u32,
    #[serde(default = "builtin_id")]
    default: String,
    #[serde(default)]
    accounts: Vec<Row>,
    #[serde(flatten)]
    more: Map<String, Value>,
}

fn first_version() -> u32 {
    1
}

fn builtin_id() -> String {
    DEFAULT.into()
}

impl Book {
    fn new(builtin_name: &str) -> Self {
        let mut book = Self {
            version: first_version(),
            default: builtin_id(),
            accounts: Vec::new(),
            more: Map::new(),
        };
        book.settle(builtin_name);
        book
    }

    /// The built-in account first and there, and only ids that can be
    /// folders, each once, are accounts.
    fn settle(&mut self, builtin_name: &str) {
        let mut seen = BTreeSet::new();
        for row in &mut self.accounts {
            if let Row::Account(entry) = row
                && !(valid_id(&entry.id) && seen.insert(entry.id.clone()))
            {
                *row = Row::Other(serde_json::to_value(&*entry).unwrap_or_default());
            }
        }
        if !seen.contains(DEFAULT) {
            let builtin = Entry {
                id: builtin_id(),
                name: builtin_name.into(),
                color: COLORS[0].into(),
                created_at_ms: 0,
                more: Map::new(),
            };
            self.accounts.insert(0, Row::Account(builtin));
        }
        self.accounts
            .sort_by_key(|row| !matches!(row, Row::Account(entry) if entry.id == DEFAULT));
    }

    pub fn accounts(&self) -> impl Iterator<Item = &Entry> {
        self.accounts.iter().filter_map(|row| match row {
            Row::Account(entry) => Some(entry),
            Row::Other(_) => None,
        })
    }

    pub fn get(&self, id: &str) -> Option<&Entry> {
        self.accounts().find(|entry| entry.id == id)
    }

    /// The default account: the built-in one when the file names none that
    /// is there.
    pub fn default(&self) -> &str {
        match self.get(&self.default) {
            Some(entry) => &entry.id,
            None => DEFAULT,
        }
    }

    fn take_off(&mut self, id: &str) {
        self.accounts
            .retain(|row| !matches!(row, Row::Account(entry) if entry.id == id));
    }

    /// Whether anything in the file means this id: a row that isn't an
    /// account here too, or a default that is gone.
    fn has_id(&self, id: &str) -> bool {
        self.default == id
            || self.accounts.iter().any(|row| match row {
                Row::Account(entry) => entry.id == id,
                Row::Other(row) => row["id"].as_str() == Some(id),
            })
    }

    fn named(&self, name: &str) -> Option<&Entry> {
        let name = name.to_lowercase();
        self.accounts()
            .find(|entry| entry.name.to_lowercase() == name)
    }

    /// "Account <n>": the next number no account has.
    fn next_name(&self) -> String {
        (self.accounts().count() + 1..)
            .map(|n| format!("Account {n}"))
            .find(|name| self.named(name).is_none())
            .expect("an endless range")
    }

    /// The first colour the fewest accounts have.
    fn next_color(&self) -> String {
        let used = |color: &str| self.accounts().filter(|e| e.color == color).count();
        COLORS
            .into_iter()
            .min_by_key(|color| used(color))
            .unwrap_or(COLORS[0])
            .into()
    }
}

/// An account made for a sign-in that is not done.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Made {
    /// Tells it from another account that has its id later.
    token: String,
    /// Its sign-in failed: until then it waits for another try.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    until_ms: Option<u64>,
    #[serde(flatten)]
    more: Map<String, Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct Provisional {
    #[serde(default)]
    accounts: BTreeMap<String, Made>,
    #[serde(flatten)]
    more: Map<String, Value>,
}

/// What a change works on.
struct Change {
    book: Book,
    made: Provisional,
    /// The account whose folder goes, once the list says it is gone.
    delete: Option<(String, Delete)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Delete {
    Everything,
    /// Only a folder nothing was written in: no CLI ran on it.
    IfEmpty,
}

/// An account held for a sign-in, or to take it away, over every process of
/// this user on this computer; let go when dropped.
#[derive(Debug)]
pub(crate) struct Hold {
    file: Option<File>,
}

impl Hold {
    /// The CLI that runs on the account now, `None` once it is gone: a later
    /// worker ends one this worker left ([`Registry::hold`]).
    pub fn runs(&self, group: Option<&Group>) {
        let Some(mut file) = self.file.as_ref() else {
            return;
        };
        let text = group.and_then(|group| serde_json::to_vec(group).ok());
        let written = file
            .set_len(0)
            .and_then(|()| file.rewind())
            .and_then(|()| file.write_all(&text.unwrap_or_default()));
        if let Err(error) = written {
            tracing::warn!(%error, "a sign-in's process could not be written down");
        }
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        // Closing it isn't enough: a process that is just being started has
        // the file too, until it becomes its program.
        if let Some(file) = &self.file {
            let _ = file.unlock();
        }
    }
}

/// An account made for a sign-in, held.
pub(crate) struct New {
    pub entry: Entry,
    /// Tells it from another account that has its id later.
    pub token: String,
    pub hold: Hold,
}

/// The accounts of one family. Every function blocks for a moment.
#[derive(Debug, Clone)]
pub(crate) struct Registry {
    /// `None`: only the built-in account, nothing on disk.
    root: Option<PathBuf>,
    builtin_name: String,
}

impl Registry {
    pub fn new(root: Option<PathBuf>, builtin_name: &str) -> Self {
        Self {
            root,
            builtin_name: builtin_name.into(),
        }
    }

    fn root(&self) -> Result<&Path, Refusal> {
        self.root
            .as_deref()
            .ok_or_else(|| Refusal::new("not_supported", "There is one account, and it stays."))
    }

    pub fn folder(&self, id: &str) -> Option<PathBuf> {
        Some(self.root.as_ref()?.join(id))
    }

    pub fn read(&self) -> Result<Book, Refusal> {
        let none = Ok(Book::new(&self.builtin_name));
        let Some(root) = &self.root else {
            return none;
        };
        // A user who can't look there at all (a container's `HOME=/root`)
        // never had an account there.
        if let Err(error) = std::fs::symlink_metadata(root)
            && matches!(
                error.kind(),
                ErrorKind::NotFound | ErrorKind::PermissionDenied | ErrorKind::NotADirectory
            )
        {
            return none;
        }
        match read_json::<Book>(&root.join("accounts.json"))? {
            Some(mut book) => {
                book.settle(&self.builtin_name);
                Ok(book)
            }
            None => none,
        }
    }

    fn made(&self) -> Result<Provisional, Refusal> {
        let Some(root) = &self.root else {
            return Ok(Provisional::default());
        };
        Ok(read_json(&root.join("provisional.json"))?.unwrap_or_default())
    }

    /// Change what the files say now and write them. An unreadable one is
    /// refused, never overwritten.
    fn change<T>(
        &self,
        change: impl FnOnce(&mut Change) -> Result<T, Refusal>,
    ) -> Result<T, Refusal> {
        let root = self.root()?;
        let _lock = lock(&root.join("accounts.lock"), LOCK_WAIT)?.ok_or_else(|| {
            Refusal::busy("Another iii on this computer is changing the accounts: try again.")
        })?;
        clear_parts(root);
        let (was, were_made) = (self.read()?, self.made()?);
        let mut now = Change {
            book: was.clone(),
            made: were_made.clone(),
            delete: None,
        };
        let answer = change(&mut now)?;
        // An account is written down as provisional before it is listed and
        // until its folder is gone: a crash between the two leaves something
        // to clean up, never an account that looks added.
        let made = root.join("provisional.json");
        let more = now
            .made
            .accounts
            .keys()
            .any(|id| !were_made.accounts.contains_key(id));
        if more {
            write_json(&made, &now.made)?;
        }
        if now.book != was {
            write_json(&root.join("accounts.json"), &now.book)?;
        }
        if let Some((id, delete)) = &now.delete {
            delete_folder(root, id, *delete)?;
        }
        if !more && now.made != were_made {
            write_json(&made, &now.made)?;
        }
        Ok(answer)
    }

    /// A new account and its folder.
    pub fn add(&self, name: Option<&str>, color: Option<&str>) -> Result<Entry, Refusal> {
        let (name, color) = (valid(name, valid_name)?, valid(color, valid_color)?);
        self.change(|now| {
            let (entry, _hold) = self.enter(now, name, color)?;
            Ok(entry)
        })
    }

    /// A new account for a sign-in, held from before anyone sees it, and
    /// provisional until [`Self::keep`].
    pub fn make(&self, name: Option<&str>, color: Option<&str>) -> Result<New, Refusal> {
        let (name, color) = (valid(name, valid_name)?, valid(color, valid_color)?);
        self.change(|now| {
            let (entry, hold) = self.enter(now, name, color)?;
            let token = uuid::Uuid::new_v4().simple().to_string();
            let made = Made {
                token: token.clone(),
                until_ms: None,
                more: Map::new(),
            };
            now.made.accounts.insert(entry.id.clone(), made);
            Ok(New { entry, token, hold })
        })
    }

    fn enter(
        &self,
        now: &mut Change,
        name: Option<String>,
        color: Option<String>,
    ) -> Result<(Entry, Hold), Refusal> {
        let root = self.root()?;
        let name = match name {
            Some(name) if now.book.named(&name).is_some() => return Err(taken(&name)),
            Some(name) => name,
            None => now.book.next_name(),
        };
        let mut held = BTreeSet::new();
        let (id, hold) = loop {
            let id = new_id(&name, |id| {
                held.contains(id)
                    || now.book.has_id(id)
                    || now.made.accounts.contains_key(id)
                    || std::fs::symlink_metadata(root.join(id)).is_ok()
            });
            match self.hold(&id)? {
                Some(hold) => break (id, hold),
                None => held.insert(id),
            };
        };
        private_folder(&root.join(&id))?;
        let entry = Entry {
            id,
            name,
            color: color.unwrap_or_else(|| now.book.next_color()),
            created_at_ms: now_ms(),
            more: Map::new(),
        };
        now.book.accounts.push(Row::Account(entry.clone()));
        Ok((entry, hold))
    }

    /// Whether anything changed.
    pub fn update(
        &self,
        id: &str,
        name: Option<&str>,
        color: Option<&str>,
    ) -> Result<bool, Refusal> {
        let (name, color) = (valid(name, valid_name)?, valid(color, valid_color)?);
        self.change(|now| {
            if let Some(name) = &name
                && now.book.named(name).is_some_and(|entry| entry.id != id)
            {
                return Err(taken(name));
            }
            let entry = now.book.accounts.iter_mut().find_map(|row| match row {
                Row::Account(entry) if entry.id == id => Some(entry),
                _ => None,
            });
            let entry = entry.ok_or_else(|| unknown_account(id))?;
            let was = entry.clone();
            if let Some(name) = name {
                entry.name = name;
            }
            if let Some(color) = color {
                entry.color = color;
            }
            Ok(*entry != was)
        })
    }

    /// Whether it was another account before.
    pub fn set_default(&self, id: &str) -> Result<bool, Refusal> {
        self.change(|now| {
            if now.book.get(id).is_none() {
                return Err(unknown_account(id));
            }
            let moved = now.book.default() != id;
            now.book.default = id.into();
            Ok(moved)
        })
    }

    /// Take an account off the list, `delete` its folder too. `false`: it
    /// was already gone. The built-in and the default one stay.
    pub fn remove(&self, id: &str, delete: bool) -> Result<bool, Refusal> {
        self.change(|now| {
            let Some(entry) = now.book.get(id) else {
                return Ok(false);
            };
            if id == DEFAULT {
                return Err(Refusal::new(
                    "is_builtin",
                    format!(
                        "{} is the built-in account: it can't be removed.",
                        entry.name
                    ),
                ));
            }
            if now.book.default() == id {
                return Err(Refusal::new(
                    "is_default",
                    format!(
                        "{} is the default account: make another one the default first.",
                        entry.name
                    ),
                ));
            }
            now.book.take_off(id);
            now.made.accounts.remove(id);
            now.delete = delete.then(|| (id.to_string(), Delete::Everything));
            Ok(true)
        })
    }

    /// What tells the account made for a sign-in that is not done from
    /// another with its id; `None` for one that stays.
    pub fn token(&self, id: &str) -> Option<String> {
        let made = self.made().ok()?.accounts.remove(id)?;
        Some(made.token)
    }

    /// Its sign-in is done: the account stays. Whether it was provisional.
    pub fn keep(&self, id: &str) -> Result<bool, Refusal> {
        if self.token(id).is_none() {
            return Ok(false);
        }
        self.change(|now| Ok(now.made.accounts.remove(id).is_some()))
    }

    /// Its sign-in failed: nobody cleans it up before `until_ms`.
    pub fn wait(&self, id: &str, token: &str, until_ms: u64) -> Result<(), Refusal> {
        self.change(|now| {
            if let Some(made) = now.made.accounts.get_mut(id)
                && made.token == token
            {
                made.until_ms = Some(until_ms);
            }
            Ok(())
        })
    }

    /// The accounts made for a sign-in that is over (or runs in another
    /// process: they are held) and no longer wait for another try, `until`
    /// then.
    pub fn left_behind(&self, until: u64) -> Vec<(String, String)> {
        self.made()
            .unwrap_or_default()
            .accounts
            .into_iter()
            .filter(|(id, made)| valid_id(id) && made.until_ms.is_none_or(|waits| waits <= until))
            .map(|(id, made)| (id, made.token))
            .collect()
    }

    /// Remove an account made for a sign-in with its folder, also one a
    /// crash left off the list. `false`: it isn't that one any more, or it
    /// was made the default and stays. To call with the account held.
    pub fn discard(&self, id: &str, token: &str, delete: Delete) -> Result<bool, Refusal> {
        self.change(|now| {
            if now
                .made
                .accounts
                .get(id)
                .is_none_or(|made| made.token != token)
            {
                return Ok(false);
            }
            now.made.accounts.remove(id);
            if now.book.default() == id {
                return Ok(false);
            }
            now.book.take_off(id);
            now.delete = Some((id.to_string(), delete));
            Ok(true)
        })
    }

    /// The accounts whose last worker didn't write down that its CLI is gone.
    pub fn left_running(&self) -> Vec<String> {
        let files = self.root.as_ref().map(std::fs::read_dir);
        let files = files.and_then(Result::ok).into_iter().flatten().flatten();
        files
            .filter(|file| file.metadata().is_ok_and(|file| file.len() > 0))
            .filter_map(|file| {
                let name = file.file_name().into_string().ok()?;
                Some(name.strip_suffix(".signing-in")?.to_string())
            })
            .collect()
    }

    /// Hold an account; `None` while something else does. The CLI of a
    /// worker that was killed is ended first.
    pub fn hold(&self, id: &str) -> Result<Option<Hold>, Refusal> {
        let Some(root) = &self.root else {
            return Ok(Some(Hold { file: None }));
        };
        let Some(mut file) = lock(&root.join(format!("{id}.signing-in")), Duration::ZERO)? else {
            return Ok(None);
        };
        let mut left = String::new();
        let _ = file.read_to_string(&mut left);
        let hold = Hold { file: Some(file) };
        if let Ok(group) = serde_json::from_str::<Group>(&left) {
            group.end();
            hold.runs(None);
        }
        Ok(Some(hold))
    }
}

/// A field that was given, checked.
fn valid(
    field: Option<&str>,
    check: fn(&str) -> Result<String, Refusal>,
) -> Result<Option<String>, Refusal> {
    given(field).map(check).transpose()
}

fn given(field: Option<&str>) -> Option<&str> {
    field.map(str::trim).filter(|text| !text.is_empty())
}

pub(crate) fn unknown_account(id: &str) -> Refusal {
    Refusal::new(
        "unknown_account",
        format!("There is no account {id:?}: it may have been removed."),
    )
}

fn taken(name: &str) -> Refusal {
    Refusal::new(
        "invalid_input",
        format!("There is already an account named {name:?}."),
    )
}

fn valid_name(name: &str) -> Result<String, Refusal> {
    if name.chars().count() > NAME_MAX || name.chars().any(char::is_control) {
        return Err(Refusal::new(
            "invalid_input",
            format!("An account name is one line of at most {NAME_MAX} characters."),
        ));
    }
    Ok(name.into())
}

fn valid_color(color: &str) -> Result<String, Refusal> {
    if !COLORS.contains(&color) {
        return Err(Refusal::new(
            "invalid_input",
            format!("The colour is one of {}.", COLORS.join(", ")),
        ));
    }
    Ok(color.into())
}

/// An id is a folder's name: `[a-z0-9-]`, at most 32, never `global`.
fn valid_id(id: &str) -> bool {
    (1..=ID_MAX).contains(&id.len())
        && id != GLOBAL
        && !id.starts_with('-')
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// The id of a new account named `name`: made once, never changed, as its
/// folder and what the CLI keeps outside it follow the id.
fn new_id(name: &str, taken: impl Fn(&str) -> bool) -> String {
    let base = slug(name);
    let free = |id: &str| id != DEFAULT && id != GLOBAL && !taken(id);
    if free(&base) {
        return base;
    }
    (2..)
        .map(|n| {
            let suffix = format!("-{n}");
            let stem = &base[..base.len().min(ID_MAX - suffix.len())];
            format!("{}{suffix}", stem.trim_end_matches('-'))
        })
        .find(|id| free(id))
        .expect("an endless range")
}

/// `name` in `[a-z0-9-]`, at most 32 characters, never empty (tmux's
/// `slug`).
fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        let c = match c {
            'a'..='z' | '0'..='9' => c,
            'à'..='å' => 'a',
            'ç' => 'c',
            'è'..='ë' => 'e',
            'ì'..='ï' => 'i',
            'ñ' => 'n',
            'ò'..='ö' => 'o',
            'ù'..='ü' => 'u',
            _ if out.is_empty() || out.ends_with('-') => continue,
            _ => '-',
        };
        out.push(c);
    }
    out.truncate(ID_MAX);
    let out = out.trim_end_matches('-');
    if out.is_empty() { "account" } else { out }.to_string()
}

fn failed(what: &str, path: &Path, error: impl std::fmt::Display) -> Refusal {
    Refusal::new("failed", format!("{what} {} ({error}).", path.display()))
}

fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<Option<T>, Refusal> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(failed("Could not read", path, error)),
    };
    serde_json::from_str(&text)
        .map(Some)
        .map_err(|error| failed("Fix or remove what can't be read,", path, error))
}

/// Whole or not at all: a new file beside it, renamed over it.
fn write_json(path: &Path, value: &impl Serialize) -> Result<(), Refusal> {
    let write = || -> std::io::Result<()> {
        let mut text = serde_json::to_vec_pretty(value)?;
        text.push(b'\n');
        let part = path.with_extension(format!("{}.part", uuid::Uuid::new_v4().simple()));
        let mut file = private_file(OpenOptions::new().write(true).create_new(true)).open(&part)?;
        let written = file.write_all(&text).and_then(|()| file.sync_all());
        drop(file);
        written
            .and_then(|()| std::fs::rename(&part, path))
            .inspect_err(|_| {
                let _ = std::fs::remove_file(&part);
            })
    };
    write().map_err(|error| failed("Could not write", path, error))
}

/// `options` for a file only this user reads.
fn private_file(options: &mut OpenOptions) -> &mut OpenOptions {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
}

/// Make `folder` (and the ones it is in) for this user only.
fn private_folder(folder: &Path) -> Result<(), Refusal> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder
        .create(folder)
        .map_err(|error| failed("Could not make", folder, error))
}

/// Delete `<root>/<id>`, and nothing a link in it points at.
fn delete_folder(root: &Path, id: &str, delete: Delete) -> Result<(), Refusal> {
    let folder = root.join(id);
    if !valid_id(id) || id == DEFAULT {
        return Err(failed("Not an account's folder:", &folder, "left as it is"));
    }
    let deleted = match delete {
        Delete::Everything => std::fs::remove_dir_all(&folder),
        Delete::IfEmpty => std::fs::remove_dir(&folder),
    };
    match deleted {
        Err(error) if error.kind() != ErrorKind::NotFound => {
            Err(failed("Could not delete", &folder, error))
        }
        _ => Ok(()),
    }
}

/// What a write that was cut short left. Under `accounts.lock`, so none is
/// under way.
fn clear_parts(root: &Path) {
    for entry in std::fs::read_dir(root).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.ends_with(".part")
            && (name.starts_with("accounts.") || name.starts_with("provisional."))
        {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// An exclusive lock on `path`, kept while the file is open; `None` when
/// another holds it for all of `wait`.
fn lock(path: &Path, wait: Duration) -> Result<Option<File>, Refusal> {
    if let Some(folder) = path.parent() {
        private_folder(folder)?;
    }
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    let file = private_file(&mut options)
        .open(path)
        .map_err(|error| failed("Could not open", path, error))?;
    let started = Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(Some(file)),
            Err(TryLockError::WouldBlock) if started.elapsed() >= wait => return Ok(None),
            Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(10)),
            Err(TryLockError::Error(error)) => return Err(failed("Could not lock", path, error)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn registry() -> (tempfile::TempDir, Registry) {
        let folder = tempfile::tempdir().unwrap();
        let registry = Registry::new(Some(folder.path().join("accounts")), "Codex");
        (folder, registry)
    }

    fn code<T: std::fmt::Debug>(result: Result<T, Refusal>) -> String {
        result.unwrap_err().code
    }

    #[test]
    fn a_new_family_has_its_built_in_account_and_no_file() {
        let (folder, registry) = registry();
        let book = registry.read().unwrap();
        let names: Vec<_> = book.accounts().map(|entry| entry.name.as_str()).collect();
        assert_eq!((book.default(), names), (DEFAULT, vec!["Codex"]));
        assert!(!folder.path().join("accounts").exists());
    }

    #[test]
    fn an_account_is_a_folder_named_once() {
        let (_folder, registry) = registry();
        let first = registry.add(Some(" Estúdio & Cia "), None).unwrap();
        assert_eq!(
            (first.id.as_str(), first.name.as_str()),
            ("estudio-cia", "Estúdio & Cia")
        );
        assert_eq!(first.color, "green", "the built-in one is blue");
        let folder = registry.folder(&first.id).unwrap();
        assert!(folder.is_dir());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |path: &Path| path.metadata().unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&folder), 0o700);
            assert_eq!(mode(&folder.with_file_name("accounts.json")), 0o600);
        }
        registry
            .update(&first.id, Some("Studio"), Some("pink"))
            .unwrap();
        let book = registry.read().unwrap();
        let entry = book.get("estudio-cia").unwrap();
        assert_eq!(
            (entry.name.as_str(), entry.color.as_str()),
            ("Studio", "pink")
        );
        assert_eq!(registry.add(None, None).unwrap().name, "Account 3");
    }

    #[test]
    fn names_and_colours_are_checked() {
        let (_folder, registry) = registry();
        registry.add(Some("Studio"), None).unwrap();
        let add = |name: &str, color: Option<&str>| code(registry.add(Some(name), color));
        assert_eq!(add("STUDIO", None), "invalid_input");
        assert_eq!(add(&"x".repeat(41), None), "invalid_input");
        assert_eq!(add("a\nb", None), "invalid_input");
        assert_eq!(add("Client", Some("red")), "invalid_input");
        assert_eq!(
            code(registry.update("studio", Some("Codex"), None)),
            "invalid_input"
        );
        assert_eq!(
            code(registry.update("client", None, None)),
            "unknown_account"
        );
        assert!(registry.update("studio", Some("studio"), None).unwrap());
        assert!(!registry.update("studio", Some("studio"), None).unwrap());
    }

    #[test]
    fn an_id_never_lands_on_what_is_there() {
        let (_folder, registry) = registry();
        // An account removed with its folder kept, then a namesake.
        registry.add(Some("Studio"), None).unwrap();
        assert!(registry.remove("studio", false).unwrap());
        assert!(registry.folder("studio").unwrap().is_dir());
        assert_eq!(registry.add(Some("Studio"), None).unwrap().id, "studio-2");
        assert_eq!(registry.add(Some("Global"), None).unwrap().id, "global-2");
        assert_eq!(registry.add(Some("Default"), None).unwrap().id, "default-2");
        assert_eq!(registry.add(Some("日本"), None).unwrap().id, "account");
        let long = registry.add(Some(&"Studio ".repeat(5)), None).unwrap();
        assert!(valid_id(&long.id), "{}", long.id);
    }

    #[test]
    fn the_built_in_and_the_default_account_stay() {
        let (_folder, registry) = registry();
        let studio = registry.add(Some("Studio"), None).unwrap().id;
        assert_eq!(code(registry.remove(DEFAULT, true)), "is_builtin");
        assert!(registry.set_default(&studio).unwrap());
        assert!(!registry.set_default(&studio).unwrap());
        assert_eq!(code(registry.remove(&studio, true)), "is_default");
        assert_eq!(code(registry.set_default("client")), "unknown_account");
        assert!(registry.set_default(DEFAULT).unwrap());
        assert!(registry.remove(&studio, true).unwrap());
        assert!(!registry.folder(&studio).unwrap().exists());
        assert!(!registry.remove(&studio, true).unwrap());
    }

    #[test]
    fn what_this_version_cannot_read_stays_as_it_was() {
        let (_folder, registry) = registry();
        registry.add(Some("Studio"), None).unwrap();
        let file = registry.root().unwrap().join("accounts.json");
        let others = [
            serde_json::json!({"id": "../etc", "name": "Bad", "color": "blue"}),
            serde_json::json!({"id": "team", "name": {"en": "Team"}, "color": "blue"}),
            serde_json::json!("client"),
            serde_json::json!({"id": "studio", "name": "Twice", "color": "blue"}),
        ];
        let text = serde_json::json!({
            "version": 1, "default": "nobody", "rules": {"mode": "off"},
            "accounts": [
                others[0], others[1],
                {"id": "studio", "name": "Studio", "color": "green", "tag": "x"},
                others[2], others[3],
            ],
        });
        std::fs::write(&file, text.to_string()).unwrap();
        // Only what is an account is one, and the built-in one is there.
        let book = registry.read().unwrap();
        let ids: Vec<_> = book.accounts().map(|entry| entry.id.as_str()).collect();
        assert_eq!((ids, book.default()), (vec![DEFAULT, "studio"], DEFAULT));
        registry.update("studio", None, Some("pink")).unwrap();
        // Neither an unread account's id nor the default's is anybody's.
        assert_eq!(registry.add(Some("Team"), None).unwrap().id, "team-2");
        assert_eq!(registry.add(Some("Nobody"), None).unwrap().id, "nobody-2");
        let written: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(written["rules"]["mode"], "off");
        assert_eq!(written["default"], "nobody");
        let rows = written["accounts"].as_array().unwrap();
        for other in &others {
            assert!(rows.contains(other), "{other} in {written}");
        }
        assert_eq!((rows[0]["id"].as_str(), rows.len()), (Some(DEFAULT), 8));
        let studio = rows.iter().find(|row| row["color"] == "pink").unwrap();
        assert_eq!(studio["tag"], "x");

        // The same for the accounts of an unfinished sign-in.
        let made = registry.make(Some("Client"), None).unwrap();
        let file = file.with_file_name("provisional.json");
        let mut text: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        text["later"] = "x".into();
        text["accounts"]["client"]["later"] = "y".into();
        std::fs::write(&file, text.to_string()).unwrap();
        registry.wait("client", &made.token, 1).unwrap();
        let written: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(written["later"], "x");
        assert_eq!(written["accounts"]["client"]["later"], "y");
        assert_eq!(written["accounts"]["client"]["until_ms"], 1);
    }

    #[test]
    fn an_unreadable_file_is_never_overwritten() {
        let (_folder, registry) = registry();
        registry.add(Some("Studio"), None).unwrap();
        let file = registry.root().unwrap().join("accounts.json");
        std::fs::write(&file, "{ half").unwrap();
        assert_eq!(code(registry.read()), "failed");
        assert_eq!(code(registry.add(Some("Client"), None)), "failed");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{ half");
    }

    #[test]
    fn a_root_nobody_can_look_into_has_no_accounts() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("file");
        std::fs::write(&file, "").unwrap();
        let registry = Registry::new(Some(file.join("accounts")), "Codex");
        assert_eq!(registry.read().unwrap().accounts().count(), 1);
        assert!(registry.add(None, None).is_err());
    }

    #[test]
    fn an_account_made_for_a_sign_in_is_held_and_kept_or_goes() {
        let (_folder, registry) = registry();
        let kept = registry.make(Some("Kept"), None).unwrap();
        let gone = registry.make(Some("Gone"), None).unwrap();
        // From the first moment, over every process.
        assert!(registry.hold("gone").unwrap().is_none());
        assert_eq!(registry.token("kept"), Some(kept.token.clone()));
        assert!(registry.keep("kept").unwrap());
        assert!(!registry.keep("kept").unwrap());
        let discard = |id, token| registry.discard(id, token, Delete::Everything);
        assert!(!discard("kept", &kept.token).unwrap());
        assert!(registry.folder("kept").unwrap().is_dir());

        // It waits for another try, then nobody waits for it.
        let left = |until| registry.left_behind(until);
        registry.wait("gone", &gone.token, 1000).unwrap();
        assert!(left(999).is_empty());
        assert_eq!(left(1000), [("gone".to_string(), gone.token.clone())]);
        drop(gone.hold);
        assert!(discard("gone", &gone.token).unwrap());
        assert!(registry.read().unwrap().get("gone").is_none());
        assert!(!registry.folder("gone").unwrap().exists());
        assert!(left(u64::MAX).is_empty());

        // Another account has the id now: what the first one's end does is
        // nothing to it.
        let again = registry.make(Some("Gone"), None).unwrap();
        assert_eq!(again.entry.id, "gone");
        assert!(!discard("gone", &gone.token).unwrap());
        registry.wait("gone", &gone.token, 5).unwrap();
        assert_eq!(left(0).len(), 1);
        // One with something in it isn't deleted as empty.
        let folder = registry.folder("gone").unwrap();
        std::fs::write(folder.join("config"), "").unwrap();
        assert!(
            registry
                .discard("gone", &again.token, Delete::IfEmpty)
                .is_err()
        );
        assert!(folder.join("config").exists() && !left(0).is_empty());
    }

    #[test]
    fn a_folder_goes_only_once_the_list_says_so() {
        let (_folder, registry) = registry();
        let root = registry.root().unwrap().to_path_buf();
        registry.add(Some("Studio"), None).unwrap();
        // The list can't be written: its place is taken by a folder.
        let part = root.join(".cut.part");
        std::fs::write(root.join("accounts.x.part"), "").unwrap();
        std::fs::write(&part, "").unwrap();
        let list = std::fs::read(root.join("accounts.json")).unwrap();
        let mode = |mode| {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&root, std::fs::Permissions::from_mode(mode)).unwrap();
            }
            #[cfg(not(unix))]
            let _: u32 = mode;
        };
        mode(0o500);
        let removed = registry.remove("studio", true);
        mode(0o700);
        // Root writes there all the same.
        if removed.is_err() {
            assert_eq!(std::fs::read(root.join("accounts.json")).unwrap(), list);
            assert!(root.join("studio").is_dir());
        }
        registry.set_default(DEFAULT).unwrap();
        assert!(
            !root.join("accounts.x.part").exists(),
            "a cut write is cleared"
        );
        assert!(part.exists(), "and nothing else");
    }

    #[test]
    fn two_processes_change_the_accounts_one_after_the_other() {
        let (_folder, registry) = registry();
        std::thread::scope(|scope| {
            for n in 0..8 {
                let registry = registry.clone();
                scope.spawn(move || registry.add(Some(&format!("Team {n}")), None).unwrap());
            }
        });
        assert_eq!(registry.read().unwrap().accounts().count(), 9);
    }

    #[test]
    fn a_family_of_one_account_writes_nothing() {
        let registry = Registry::new(None, "Antigravity");
        let book = registry.read().unwrap();
        assert_eq!(book.get(DEFAULT).unwrap().name, "Antigravity");
        assert_eq!(code(registry.add(None, None)), "not_supported");
        assert!(registry.hold(DEFAULT).unwrap().is_some());
        assert!(!registry.keep(DEFAULT).unwrap());
    }
}
