//! A family's accounts on disk: `<root>/accounts.json` (who they are and
//! which one is the default), one folder per account `<root>/<id>`, and
//! `<root>/provisional.json` (the accounts made for a sign-in that is not
//! done, D108, and the removed ones whose folder is still there). The
//! built-in account, `default`, keeps its sign-in in the CLI's own folder,
//! which nothing here ever deletes.
//!
//! Two engines on one computer share these files: a change is made under
//! `accounts.lock`, on what the file says then, and renamed into place. What
//! signs an account in or takes it away holds `<id>.signing-in` meanwhile, so
//! another process does neither; beside it, `<id>.running` says what a
//! sign-in's CLI runs as, from before it starts. The lock files stay when
//! their account goes: a deleted one could be held by two.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{File, OpenOptions, TryLockError};
use std::io::{ErrorKind, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::group::{Group, Starting, is_known};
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
    /// Its start's, which goes on with this account when it is tried again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    client_ref: Option<String>,
    #[serde(flatten)]
    more: Map<String, Value>,
}

/// One of these, or what this version can't read, written back as it was:
/// its account is nobody's to touch.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
enum MadeRow {
    Made(Made),
    Other(Value),
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct Provisional {
    #[serde(default)]
    accounts: BTreeMap<String, MadeRow>,
    /// The accounts a person removed with their files, until their folder is
    /// gone.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    removed: BTreeMap<String, Value>,
    #[serde(flatten)]
    more: Map<String, Value>,
}

impl Provisional {
    fn made(&mut self, id: &str, token: &str) -> Option<&mut Made> {
        match self.accounts.get_mut(id)? {
            MadeRow::Made(made) if made.token == token => Some(made),
            _ => None,
        }
    }

    /// The account on the list that was made for this `client_ref`.
    fn made_for(&self, client_ref: &str, book: &Book) -> Option<&String> {
        let mut made = self.accounts.iter();
        let made = made.find(|(id, made)| {
            matches!(made, MadeRow::Made(made) if made.client_ref.as_deref() == Some(client_ref))
                && book.get(id).is_some()
        });
        made.map(|(id, _)| id)
    }
}

/// What a change works on.
struct Change {
    book: Book,
    made: Provisional,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Delete {
    Everything,
    /// Only a folder nothing was written in: no CLI ran on it.
    IfEmpty,
}

/// How an account went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Went {
    /// It wasn't there to go.
    Not,
    Whole,
    /// Off the list; its folder is still there, and why. It is tried again
    /// ([`Registry::finish`], [`Registry::discard`]).
    FolderStays(String),
}

/// An account held for a sign-in, or to take it away, over every process of
/// this user on this computer; let go when dropped.
#[derive(Debug, Default)]
pub(crate) struct Hold {
    lock: Option<File>,
    /// `<id>.running`, which is there only while something may run.
    record: Option<PathBuf>,
    /// The process groups of its sign-ins, a line each as they are written
    /// down: a later worker ends one this worker left ([`Registry::hold`]).
    /// One stays until it is proven gone. An earlier worker's [`Starting`] is
    /// a line too, and what a line that can't be read is taken for.
    groups: Vec<String>,
    /// The CLI this one starts, until its group is known.
    starting: Option<String>,
}

impl Hold {
    /// Start a CLI that runs for `limit` at most, and nothing that isn't
    /// written down: first that it starts, then the `group` it runs in. When
    /// either can't be, `start`'s CLI is dropped, which ends it. Blocking,
    /// like the rest.
    pub fn start<T>(
        &mut self,
        limit: Duration,
        start: impl FnOnce() -> Result<T, Refusal>,
        group: impl FnOnce(&T) -> Option<Group>,
    ) -> Result<T, Refusal> {
        self.starting = serde_json::to_string(&Starting::at(now_ms(), limit)).ok();
        let started = self.write().and_then(|()| {
            let started = start()?;
            // Where the computer doesn't tell the group, that it starts is all
            // a later worker finds.
            if let Some(group) = group(&started) {
                self.groups.extend(serde_json::to_string(&group));
                self.starting = None;
                self.write()?;
            }
            Ok(started)
        });
        if started.is_err() {
            self.over();
        }
        started
    }

    /// Its CLI should be gone, and so should those of earlier sign-ins: end
    /// what is left of them, and forget what is proven gone.
    pub fn over(&mut self) {
        let before = self.groups.len();
        self.groups.retain(|line| {
            let group: Option<Group> = serde_json::from_str(line).ok();
            let starting: Option<Starting> = serde_json::from_str(line).ok();
            let gone = group.is_some_and(|group| group.end())
                || starting.is_some_and(|starting| starting.over());
            !gone
        });
        let started = self.starting.take().is_some();
        if (started || self.groups.len() != before)
            && let Err(error) = self.write()
        {
            // Another look finds the same, and what it says is gone.
            tracing::warn!(
                error = error.message,
                "what a sign-in ran as stays written down"
            );
        }
    }

    /// Whether something of a sign-in may still run and write one.
    pub fn may_run(&self) -> bool {
        !self.groups.is_empty()
    }

    fn write(&self) -> Result<(), Refusal> {
        let Some(record) = &self.record else {
            return Ok(());
        };
        let lines: Vec<&str> = self
            .groups
            .iter()
            .chain(&self.starting)
            .map(String::as_str)
            .collect();
        let written = if lines.is_empty() {
            std::fs::remove_file(record)
        } else {
            // Its holder alone writes it: one name is enough, and what a
            // crash left there is written over.
            let part = record.with_extension("running.part");
            replace(record, &part, lines.join("\n").as_bytes())
        };
        match written {
            Err(error) if !(lines.is_empty() && error.kind() == ErrorKind::NotFound) => {
                Err(failed("Could not write", record, error))
            }
            _ => Ok(()),
        }
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        // Closing it isn't enough: a process that is just being started has
        // the file too, until it becomes its program.
        if let Some(lock) = &self.lock {
            let _ = lock.unlock();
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
    /// The CLI's own folder.
    builtin: Option<PathBuf>,
    /// How long a sign-in runs at most.
    limit: Duration,
}

impl Registry {
    pub fn new(
        root: Option<PathBuf>,
        builtin_name: &str,
        builtin: Option<PathBuf>,
        limit: Duration,
    ) -> Self {
        Self {
            root,
            builtin_name: builtin_name.into(),
            builtin,
            limit,
        }
    }

    /// Refused when the CLI's own folder is among the added accounts': one of
    /// them would be the built-in one too, and removing it would delete the
    /// CLI's own. Asked before anything is done, as a link may lead there
    /// since.
    pub fn apart(&self) -> Result<(), Refusal> {
        let (Some(root), Some(builtin)) = (&self.root, &self.builtin) else {
            return Ok(());
        };
        let accounts = leads_to(root);
        let inside = leads_to(builtin)
            .ancestors()
            .any(|folder| is_one(folder, &accounts));
        if !(inside || builtin.starts_with(root)) {
            return Ok(());
        }
        Err(Refusal::new(
            "failed",
            format!(
                "{}'s own folder ({}) is inside the folder of its other accounts ({}): start its \
                 worker without the variable that points there.",
                self.builtin_name,
                builtin.display(),
                root.display(),
            ),
        ))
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
        };
        let answer = change(&mut now)?;
        // An account is written down as provisional before it is listed, and
        // as removed before it is off the list: a crash between the two
        // leaves something to clean up, never an account that looks added or
        // a folder nobody knows of.
        let made = root.join("provisional.json");
        let (mut accounts, mut removed) = (now.made.accounts.keys(), now.made.removed.keys());
        let more = accounts.any(|id| !were_made.accounts.contains_key(id))
            || removed.any(|id| !were_made.removed.contains_key(id));
        if more {
            write_json(&made, &now.made)?;
        }
        if now.book != was {
            write_json(&root.join("accounts.json"), &now.book)?;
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
    pub fn make(
        &self,
        name: Option<&str>,
        color: Option<&str>,
        client_ref: Option<&str>,
    ) -> Result<New, Refusal> {
        let (name, color) = (valid(name, valid_name)?, valid(color, valid_color)?);
        self.change(|now| {
            // Another process may have made it since this one looked.
            if client_ref.is_some_and(|it| now.made.made_for(it, &now.book).is_some()) {
                return Err(Refusal::busy(
                    "This sign-in was just started on another iii of this computer: try again.",
                ));
            }
            let (entry, hold) = self.enter(now, name, color)?;
            let token = uuid::Uuid::new_v4().simple().to_string();
            let made = Made {
                token: token.clone(),
                until_ms: None,
                client_ref: client_ref.map(str::to_string),
                more: Map::new(),
            };
            now.made
                .accounts
                .insert(entry.id.clone(), MadeRow::Made(made));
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
                    || now.made.removed.contains_key(id)
                    || std::fs::symlink_metadata(root.join(id)).is_ok()
            });
            // Nor one where something of a sign-in may still run. Ending it
            // takes a while, and others wait for this lock.
            match self.take(&id)? {
                Some(hold) if !hold.may_run() => break (id, hold),
                _ => held.insert(id),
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

    /// Take an account off the list, `delete` its folder too, now or as soon
    /// as nothing of a sign-in may still run on it ([`Self::finish`]). The
    /// built-in and the default one stay.
    pub fn remove(&self, id: &str, delete: bool, hold: &Hold) -> Result<Went, Refusal> {
        let removed = self.change(|now| {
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
            if delete {
                let removed = serde_json::json!({ "at_ms": now_ms() });
                now.made.removed.insert(id.into(), removed);
            }
            Ok(true)
        })?;
        Ok(match (removed, delete) {
            (false, _) => Went::Not,
            (true, false) => Went::Whole,
            // It is off the list whatever comes next.
            (true, true) => match self.finish(id, hold) {
                Ok(Went::Not) => Went::Whole,
                Ok(went) => went,
                Err(later) => Went::FolderStays(later.message),
            },
        })
    }

    /// The accounts a person removed whose folder is still there.
    pub fn removed(&self) -> Vec<String> {
        let made = self.made().unwrap_or_default();
        made.removed.into_keys().collect()
    }

    /// Delete the folder of an account that was removed.
    pub fn finish(&self, id: &str, hold: &Hold) -> Result<Went, Refusal> {
        let root = self.root()?;
        let gone = self.change(|now| {
            // Its removal was cut short before the list said so: it stays.
            if now.book.has_id(id) {
                now.made.removed.remove(id);
            }
            Ok(now.made.removed.contains_key(id))
        })?;
        if !gone {
            return Ok(Went::Not);
        }
        if hold.may_run() {
            let why = "something of an earlier sign-in may still run on it";
            return Ok(Went::FolderStays(why.into()));
        }
        // Without `accounts.lock`: a big folder takes a while.
        if let Err(error) = self.delete_folder(root, id, Delete::Everything) {
            return Ok(Went::FolderStays(error));
        }
        // Should this fail, another look finds no folder and crosses it off.
        let _ = self.change(|now| Ok(now.made.removed.remove(id)));
        Ok(Went::Whole)
    }

    /// Delete `<root>/<id>`, and nothing a link in it points at; `Err` says why
    /// it is still there.
    fn delete_folder(&self, root: &Path, id: &str, delete: Delete) -> Result<(), String> {
        if !valid_id(id) || id == DEFAULT {
            return Err("it isn't an account's".into());
        }
        // Right before: a link may have been changed since the last time.
        self.apart().map_err(|refusal| refusal.message)?;
        let folder = root.join(id);
        let deleted = match delete {
            Delete::Everything => std::fs::remove_dir_all(&folder),
            Delete::IfEmpty => std::fs::remove_dir(&folder),
        };
        match deleted {
            Err(error) if error.kind() != ErrorKind::NotFound => Err(error.to_string()),
            _ => Ok(()),
        }
    }

    /// What tells the account made for a sign-in that is not done from
    /// another with its id; `None` for one that stays.
    pub fn token(&self, id: &str) -> Result<Option<String>, Refusal> {
        Ok(match self.made()?.accounts.remove(id) {
            Some(MadeRow::Made(made)) => Some(made.token),
            Some(MadeRow::Other(_)) | None => None,
        })
    }

    /// The account made for the sign-in with this `client_ref`, while it isn't
    /// done.
    pub fn made_for(&self, client_ref: &str) -> Result<Option<String>, Refusal> {
        let (book, made) = (self.read()?, self.made()?);
        Ok(made.made_for(client_ref, &book).cloned())
    }

    /// Its sign-in is done: the account stays. Whether it was provisional.
    pub fn keep(&self, id: &str) -> Result<bool, Refusal> {
        if self.token(id)?.is_none() {
            return Ok(false);
        }
        self.change(|now| Ok(now.made.accounts.remove(id).is_some()))
    }

    /// Its sign-in failed: nobody cleans it up before `until_ms`.
    pub fn wait(&self, id: &str, token: &str, until_ms: u64) -> Result<(), Refusal> {
        self.change(|now| {
            if let Some(made) = now.made.made(id, token) {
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
            .filter_map(|(id, made)| match made {
                MadeRow::Made(made) if valid_id(&id) => Some((id, made)),
                _ => None,
            })
            .filter(|(_, made)| made.until_ms.is_none_or(|waits| waits <= until))
            .map(|(id, made)| (id, made.token))
            .collect()
    }

    /// Remove an account made for a sign-in with its folder, also one a
    /// crash left off the list. `Not`: it isn't that one any more, or it was
    /// made the default and stays. Not empty when it should be: it stays on
    /// the list. To call with the account held.
    pub fn discard(&self, id: &str, token: &str, delete: Delete) -> Result<Went, Refusal> {
        let root = self.root()?;
        let goes = self.change(|now| {
            if now.made.made(id, token).is_none() {
                return Ok(false);
            }
            if now.book.default() == id {
                now.made.accounts.remove(id);
                return Ok(false);
            }
            // An empty one may go first: nothing is lost with it.
            if delete == Delete::IfEmpty {
                self.delete_folder(root, id, delete)
                    .map_err(|error| failed("Could not delete", &root.join(id), error))?;
            }
            now.book.take_off(id);
            Ok(true)
        })?;
        if !goes {
            return Ok(Went::Not);
        }
        // It is provisional until its folder is gone. Another look asks again
        // whether it holds nothing.
        if let Err(error) = self.delete_folder(root, id, delete) {
            return Ok(Went::FolderStays(error));
        }
        let _ = self.change(|now| Ok(now.made.accounts.remove(id)));
        Ok(Went::Whole)
    }

    /// The accounts whose last worker didn't write down that its CLI is gone.
    pub fn left_running(&self) -> Vec<String> {
        let files = self.root.as_ref().map(std::fs::read_dir);
        let files = files.and_then(Result::ok).into_iter().flatten().flatten();
        files
            .filter_map(|file| {
                let name = file.file_name().into_string().ok()?;
                Some(name.strip_suffix(".running")?.to_string())
            })
            .collect()
    }

    /// Hold an account; `None` while something else does. The CLI of a
    /// worker that was killed is ended first, which may take a while.
    pub fn hold(&self, id: &str) -> Result<Option<Hold>, Refusal> {
        let mut hold = self.take(id)?;
        if let Some(hold) = &mut hold {
            hold.over();
        }
        Ok(hold)
    }

    /// [`Self::hold`] without ending anything.
    fn take(&self, id: &str) -> Result<Option<Hold>, Refusal> {
        let Some(root) = &self.root else {
            return Ok(Some(Hold::default()));
        };
        let Some(lock) = lock(&root.join(format!("{id}.signing-in")), Duration::ZERO)? else {
            return Ok(None);
        };
        let record = root.join(format!("{id}.running"));
        let groups = match std::fs::read(&record) {
            Ok(groups) => groups,
            Err(error) if error.kind() == ErrorKind::NotFound => Vec::new(),
            Err(error) => return Err(failed("Could not read", &record, error)),
        };
        let groups = String::from_utf8_lossy(&groups);
        let groups = groups.lines().filter(|line| !line.trim().is_empty());
        let mut hold = Hold {
            groups: groups.map(str::to_string).collect(),
            starting: None,
            lock: Some(lock),
            record: Some(record),
        };
        // Broken, or another version's: nobody can tell what runs, and it has
        // an end all the same.
        if !hold.groups.iter().all(|line| is_known(line)) {
            let starting = Starting::at(written_ms(hold.record.as_deref()), self.limit);
            let starting = serde_json::to_string(&starting).unwrap_or_default();
            hold.groups.retain(|line| is_known(line));
            hold.groups.push(starting);
            // Which boot it was in is known after the next one.
            let _ = hold.write();
        }
        Ok(Some(hold))
    }
}

/// When a file was written; now, when nobody can tell.
fn written_ms(path: Option<&Path>) -> u64 {
    let modified = path.and_then(|path| path.metadata().ok()?.modified().ok());
    let since = modified.and_then(|at| at.duration_since(UNIX_EPOCH).ok());
    since.map_or_else(now_ms, |since| since.as_millis() as u64)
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

/// Where `path` leads, through links, also when nothing is there yet: as far as
/// it goes, and then what is left of it. A link in circles leads nowhere.
fn leads_to(path: &Path) -> PathBuf {
    fn follow(path: &Path, links: u8) -> PathBuf {
        if let Ok(real) = path.canonicalize() {
            return real;
        }
        let Some(folder) = path.parent() else {
            return path.into();
        };
        // To something that isn't there yet.
        if let (Ok(to), 1..) = (path.read_link(), links) {
            return follow(&folder.join(to), links - 1);
        }
        let folder = follow(folder, links);
        match path.components().next_back() {
            Some(Component::ParentDir) => folder.parent().unwrap_or(&folder).into(),
            Some(last) => folder.join(last),
            None => folder,
        }
    }
    let path = std::path::absolute(path).unwrap_or_else(|_| path.into());
    // As many as the system follows.
    follow(&path, 40)
}

/// Whether both are one folder, also when only the system knows (where `A` is
/// `a`).
fn is_one(folder: &Path, other: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let id = |path: &Path| path.metadata().map(|it| (it.dev(), it.ino())).ok();
        if let (Some(folder), Some(other)) = (id(folder), id(other)) {
            return folder == other;
        }
    }
    folder == other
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

fn write_json(path: &Path, value: &impl Serialize) -> Result<(), Refusal> {
    let write = || -> std::io::Result<()> {
        let mut text = serde_json::to_vec_pretty(value)?;
        text.push(b'\n');
        let part = path.with_extension(format!("{}.part", uuid::Uuid::new_v4().simple()));
        replace(path, &part, &text)
    };
    write().map_err(|error| failed("Could not write", path, error))
}

/// Whole or not at all: `part`, a file beside it, is renamed over it.
fn replace(path: &Path, part: &Path, text: &[u8]) -> std::io::Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    let mut file = private_file(&mut options).open(part)?;
    let written = file.write_all(text).and_then(|()| file.sync_all());
    drop(file);
    written
        .and_then(|()| std::fs::rename(part, path))
        .inspect_err(|_| {
            let _ = std::fs::remove_file(part);
        })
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
    use std::time::SystemTime;

    use super::*;

    fn registry() -> (tempfile::TempDir, Registry) {
        let folder = tempfile::tempdir().unwrap();
        let registry = Registry::new(Some(folder.path().join("accounts")), "Codex", None, LONG);
        (folder, registry)
    }

    /// Longer than any test takes.
    const LONG: Duration = Duration::from_secs(900);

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
        assert_eq!(
            registry.remove("studio", false, &Hold::default()).unwrap(),
            Went::Whole
        );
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
        assert_eq!(
            code(registry.remove(DEFAULT, true, &Hold::default())),
            "is_builtin"
        );
        assert!(registry.set_default(&studio).unwrap());
        assert!(!registry.set_default(&studio).unwrap());
        assert_eq!(
            code(registry.remove(&studio, true, &Hold::default())),
            "is_default"
        );
        assert_eq!(code(registry.set_default("client")), "unknown_account");
        assert!(registry.set_default(DEFAULT).unwrap());
        assert_eq!(
            registry.remove(&studio, true, &Hold::default()).unwrap(),
            Went::Whole
        );
        assert!(!registry.folder(&studio).unwrap().exists());
        assert_eq!(
            registry.remove(&studio, true, &Hold::default()).unwrap(),
            Went::Not
        );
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
        let made = registry.make(Some("Client"), None, None).unwrap();
        let file = file.with_file_name("provisional.json");
        let mut text: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        text["later"] = "x".into();
        text["accounts"]["client"]["later"] = "y".into();
        text["accounts"]["studio"] = serde_json::json!({"made": "in another way"});
        text["accounts"]["desk"] = 7.into();
        std::fs::write(&file, text.to_string()).unwrap();
        // Nobody deletes them, and nothing takes their ids.
        assert_eq!(registry.left_behind(u64::MAX).len(), 1);
        assert_eq!(registry.token("studio").unwrap(), None);
        assert_eq!(registry.add(Some("Desk"), None).unwrap().id, "desk-2");
        registry.wait("client", &made.token, 1).unwrap();
        let written: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(written["later"], "x");
        assert_eq!(written["accounts"]["studio"], text["accounts"]["studio"]);
        assert_eq!(written["accounts"]["desk"], 7);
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
        let registry = Registry::new(Some(file.join("accounts")), "Codex", None, LONG);
        assert_eq!(registry.read().unwrap().accounts().count(), 1);
        assert!(registry.add(None, None).is_err());
    }

    #[test]
    fn an_account_made_for_a_sign_in_is_held_and_kept_or_goes() {
        let (_folder, registry) = registry();
        let kept = registry.make(Some("Kept"), None, None).unwrap();
        let gone = registry.make(Some("Gone"), None, None).unwrap();
        // From the first moment, over every process.
        assert!(registry.hold("gone").unwrap().is_none());
        assert_eq!(registry.token("kept").unwrap(), Some(kept.token.clone()));
        assert!(registry.keep("kept").unwrap());
        assert!(!registry.keep("kept").unwrap());
        let discard = |id, token| registry.discard(id, token, Delete::Everything);
        assert_eq!(discard("kept", &kept.token).unwrap(), Went::Not);
        assert!(registry.folder("kept").unwrap().is_dir());

        // It waits for another try, then nobody waits for it.
        let left = |until| registry.left_behind(until);
        registry.wait("gone", &gone.token, 1000).unwrap();
        assert!(left(999).is_empty());
        assert_eq!(left(1000), [("gone".to_string(), gone.token.clone())]);
        drop(gone.hold);
        assert_eq!(discard("gone", &gone.token).unwrap(), Went::Whole);
        assert!(registry.read().unwrap().get("gone").is_none());
        assert!(!registry.folder("gone").unwrap().exists());
        assert!(left(u64::MAX).is_empty());

        // Another account has the id now: what the first one's end does is
        // nothing to it.
        let again = registry.make(Some("Gone"), None, None).unwrap();
        assert_eq!(again.entry.id, "gone");
        assert_eq!(discard("gone", &gone.token).unwrap(), Went::Not);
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
    fn a_retry_finds_the_account_made_for_it() {
        let (_folder, registry) = registry();
        let made = registry
            .make(Some("Studio"), None, Some("window-1"))
            .unwrap();
        registry.make(Some("Client"), None, None).unwrap();
        let found = |client_ref| registry.made_for(client_ref).unwrap();
        assert_eq!(found("window-1").as_deref(), Some("studio"));
        assert_eq!(found("window-2"), None);
        // Also one that looked before it was made.
        let again = || registry.make(None, None, Some("window-1"));
        assert_eq!(again().err().unwrap().code, "busy");
        assert_eq!(registry.read().unwrap().accounts().count(), 3);
        drop(made);
        registry.keep("studio").unwrap();
        assert_eq!(found("window-1"), None);
        assert!(again().is_ok());
        // What can't be read says nothing about it.
        let file = registry.root().unwrap().join("provisional.json");
        std::fs::write(file, "{ half").unwrap();
        assert_eq!(code(registry.keep("client")), "failed");
        assert_eq!(code(registry.token("client")), "failed");
    }

    #[test]
    #[cfg(unix)]
    fn the_clis_own_folder_is_known_through_any_link() {
        use std::os::unix::fs::symlink;
        let folder = tempfile::tempdir().unwrap();
        let at = |path: &str| folder.path().join(path);
        let apart = |builtin: &str| {
            Registry::new(Some(at("accounts")), "Codex", Some(at(builtin)), LONG)
                .apart()
                .is_ok()
        };
        symlink(at("accounts"), at("alias")).unwrap();
        symlink("alias", at("again")).unwrap();
        symlink("circle", at("circle")).unwrap();
        std::fs::create_dir_all(at("deep/down")).unwrap();
        symlink("../../accounts/client", at("deep/down/up")).unwrap();
        // Before anything is there, and after.
        for there in [false, true] {
            if there {
                std::fs::create_dir_all(at("accounts/client")).unwrap();
            }
            for inside in [
                "accounts",
                "accounts/client",
                "alias/client",
                "again/client/deeper",
                "deep/down/up",
                "deep/../alias/client",
                "nowhere/../accounts/client",
            ] {
                assert!(!apart(inside), "{inside}, there: {there}");
            }
            for outside in ["own", "accounts-2", "circle/own", "alias/../own", "."] {
                assert!(apart(outside), "{outside}, there: {there}");
            }
        }
        // Where the case makes no other folder.
        if at("ACCOUNTS").exists() {
            assert!(!apart("ACCOUNTS/client"));
        }
        // Nothing is deleted there, whoever forgot to ask.
        let own = Some(at("alias/client-2"));
        let registry = Registry::new(Some(at("accounts")), "Codex", own, LONG);
        assert_eq!(registry.add(Some("Client"), None).unwrap().id, "client-2");
        let went = registry.remove("client-2", true, &Hold::default());
        assert!(matches!(went.unwrap(), Went::FolderStays(_)));
        assert!(at("accounts/client-2").is_dir());
    }

    /// A process in a group of its own, and that group.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn running() -> (std::process::Child, Group) {
        use std::os::unix::process::CommandExt;
        use std::process::Stdio;
        let mut sleep = std::process::Command::new("sleep");
        // Nobody waits for its output, should the test fail.
        sleep.stdout(Stdio::null()).stderr(Stdio::null());
        let child = sleep.arg("600").process_group(0).spawn().unwrap();
        let group = Group::of(child.id() as i32).unwrap();
        (child, group)
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn written_down(hold: &mut Hold, group: &Group) {
        hold.start(LONG, || Ok(()), |()| Some(group.clone()))
            .unwrap();
    }

    #[test]
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn an_id_whose_cli_may_still_run_is_avoided_and_nothing_is_ended_there() {
        let (_folder, registry) = registry();
        registry.add(None, None).unwrap();
        let (mut child, group) = running();
        let mut hold = registry.hold("client").unwrap().unwrap();
        written_down(&mut hold, &group);
        drop(hold);
        // Its end would hold up everybody who waits for the list.
        assert_eq!(registry.add(Some("Client"), None).unwrap().id, "client-2");
        assert!(child.try_wait().unwrap().is_none());
        // Who holds the account ends it, and forgets it once it is gone.
        assert_eq!(registry.left_running(), ["client"]);
        assert!(!registry.hold("client").unwrap().unwrap().may_run());
        child.wait().unwrap();
        assert!(registry.left_running().is_empty());
    }

    #[test]
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn what_ran_on_an_account_is_forgotten_only_once_it_is_gone() {
        let (_folder, registry) = registry();
        let id = registry.add(Some("Studio"), None).unwrap().id;
        let record = registry.root().unwrap().join("studio.running");
        // Another version's: nobody can tell what ran.
        std::fs::write(&record, "{\"later\": 4}").unwrap();
        let (mut child, group) = running();
        let mut hold = registry.hold(&id).unwrap().unwrap();
        assert!(hold.may_run());
        written_down(&mut hold, &group);
        hold.over();
        assert!(hold.may_run());
        assert_eq!(std::fs::read_to_string(&record).unwrap().lines().count(), 1);
        child.wait().unwrap();
        drop(hold);
        std::fs::remove_file(&record).unwrap();
        assert!(!registry.hold(&id).unwrap().unwrap().may_run());
    }

    #[test]
    fn a_line_nobody_can_read_keeps_an_account_for_as_long_as_a_sign_in() {
        let (_folder, registry) = registry();
        registry.add(Some("Studio"), None).unwrap();
        let record = registry.root().unwrap().join("studio.running");
        let may_run = || registry.hold("studio").unwrap().unwrap().may_run();
        let written = |line: &[u8], ago: Duration| {
            std::fs::write(&record, line).unwrap();
            let file = File::options().write(true).open(&record).unwrap();
            file.set_modified(SystemTime::now() - ago).unwrap();
        };
        let broken: [&[u8]; 4] = [
            b"{\"later\": 4}",
            b"\xff\xfe",
            // No group a sign-in has: nothing would ever say that it is gone.
            br#"{"pid":1,"boot":"b","started":"4"}"#,
            br#"{"pid":-7,"boot":"b","started":"4"}"#,
        ];
        for line in broken {
            let line_is = String::from_utf8_lossy(line);
            written(line, LONG - Duration::from_secs(60));
            assert!(may_run() && may_run(), "{line_is}");
            written(line, LONG);
            assert!(!may_run() && !record.exists(), "{line_is}");
        }
        // Nor does it outlive the computer's restart.
        written(b"later", Duration::ZERO);
        assert!(may_run());
        let mut line: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&record).unwrap()).unwrap();
        if line["boot"].is_string() {
            line["boot"] = "before".into();
            std::fs::write(&record, line.to_string()).unwrap();
            assert!(!may_run() && !record.exists());
        }
    }

    #[test]
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn what_runs_is_written_down_whole_or_not_at_all() {
        use std::io::Read;
        let (_folder, registry) = registry();
        let root = registry.root().unwrap().to_path_buf();
        let id = registry.add(Some("Studio"), None).unwrap().id;
        let record = root.join("studio.running");
        let (mut child, group) = running();
        // A worker that was killed while it wrote.
        std::fs::write(root.join("studio.running.part"), "{\"pid\": 4").unwrap();
        assert!(registry.left_running().is_empty());
        let mut hold = registry.hold(&id).unwrap().unwrap();
        assert!(!hold.may_run());
        written_down(&mut hold, &group);
        let whole = serde_json::to_string(&group).unwrap();
        assert_eq!(std::fs::read_to_string(&record).unwrap(), whole);
        // Whoever reads it meanwhile has the one before, never half of it.
        let mut before = File::open(&record).unwrap();
        written_down(&mut hold, &group);
        let mut read = String::new();
        before.read_to_string(&mut read).unwrap();
        assert_eq!(read, whole);
        assert!(!root.join("studio.running.part").exists());
        // Nothing runs any more, and nothing says that something did.
        hold.over();
        assert!(!hold.may_run() && !record.exists());
        child.wait().unwrap();
    }

    #[test]
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn nothing_runs_that_is_not_written_down() {
        let (_folder, registry) = registry();
        let id = registry.add(Some("Studio"), None).unwrap().id;
        let record = registry.root().unwrap().join("studio.running");
        let blocked = registry.root().unwrap().join("studio.running.part");
        let mut hold = registry.hold(&id).unwrap().unwrap();
        // Not that it starts: then it doesn't.
        std::fs::create_dir(&blocked).unwrap();
        let start = || -> Result<(), Refusal> { panic!("it runs") };
        assert_eq!(code(hold.start(LONG, start, |()| None)), "failed");
        std::fs::remove_dir(&blocked).unwrap();
        // Not what it runs as: then it is ended.
        let mut child = None;
        let start = || {
            assert!(record.exists());
            std::fs::create_dir(&blocked).unwrap();
            let (runs, group) = running();
            child = Some(runs);
            Ok(group)
        };
        let started = hold.start(LONG, start, |group| Some(group.clone()));
        assert_eq!(code(started), "failed");
        let (mut child, until) = (child.unwrap(), Instant::now() + Duration::from_secs(20));
        while child.try_wait().unwrap().is_none() {
            assert!(Instant::now() < until, "it runs on");
            std::thread::sleep(Duration::from_millis(10));
        }
        hold.over();
        assert!(!hold.may_run() && !record.exists());
        // One that didn't start leaves nothing.
        std::fs::remove_dir(&blocked).unwrap();
        let start = || Err::<(), _>(Refusal::busy("not now"));
        assert_eq!(code(hold.start(LONG, start, |()| None)), "busy");
        assert!(!hold.may_run() && !record.exists());
    }

    #[test]
    fn a_worker_killed_while_its_cli_starts_keeps_the_account_for_a_while() {
        let (_folder, registry) = registry();
        registry.add(Some("Studio"), None).unwrap();
        let record = registry.root().unwrap().join("studio.running");
        let killed = |limit| {
            let mut hold = registry.hold("studio").unwrap().unwrap();
            assert!(!hold.may_run());
            hold.start(limit, || Ok(()), |()| None).unwrap();
            hold
        };
        // The one that started it knows when it is gone.
        let mut hold = killed(LONG);
        assert!(record.exists());
        hold.over();
        assert!(!hold.may_run() && !record.exists());
        drop(hold);

        drop(killed(LONG));
        assert_eq!(registry.left_running(), ["studio"]);
        let hold = registry.hold("studio").unwrap().unwrap();
        assert!(hold.may_run());
        drop(hold);
        std::fs::remove_file(&record).unwrap();
        // Not for good.
        drop(killed(Duration::from_millis(1)));
        std::thread::sleep(Duration::from_millis(5));
        assert!(!registry.hold("studio").unwrap().unwrap().may_run());
        assert!(!record.exists());
    }

    #[test]
    fn a_folder_something_may_still_write_in_goes_later() {
        let (_folder, registry) = registry();
        registry.add(Some("Studio"), None).unwrap();
        let folder = registry.folder("studio").unwrap();
        std::fs::write(registry.root().unwrap().join("studio.running"), "later").unwrap();
        let hold = registry.hold("studio").unwrap().unwrap();
        let went = registry.remove("studio", true, &hold).unwrap();
        assert!(matches!(went, Went::FolderStays(_)));
        assert!(registry.read().unwrap().get("studio").is_none() && folder.is_dir());
        assert!(matches!(
            registry.finish("studio", &hold).unwrap(),
            Went::FolderStays(_)
        ));
        assert_eq!(registry.removed(), ["studio"]);
        assert_eq!(registry.add(Some("Studio"), None).unwrap().id, "studio-2");
        let gone = registry.finish("studio", &Hold::default()).unwrap();
        assert_eq!(gone, Went::Whole);
        assert!(!folder.exists() && registry.removed().is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_that_cannot_go_yet_is_not_forgotten() {
        use std::os::unix::fs::PermissionsExt;
        if root_runs_this() {
            return;
        }
        let (_folder, registry) = registry();
        let made = registry.make(Some("Studio"), None, None).unwrap();
        let folder = registry.folder("studio").unwrap();
        let kept = folder.join("kept");
        std::fs::create_dir(&kept).unwrap();
        std::fs::write(kept.join("file"), "").unwrap();
        let mode = |mode| std::fs::set_permissions(&kept, std::fs::Permissions::from_mode(mode));
        mode(0o500).unwrap();
        let discard = || registry.discard("studio", &made.token, Delete::Everything);
        assert!(matches!(discard().unwrap(), Went::FolderStays(_)));
        // Off the list, and still somebody's to clean up.
        assert!(registry.read().unwrap().get("studio").is_none());
        assert_eq!(registry.left_behind(0).len(), 1);
        assert_eq!(registry.add(Some("Studio"), None).unwrap().id, "studio-2");
        mode(0o700).unwrap();
        assert_eq!(discard().unwrap(), Went::Whole);
        assert!(!folder.exists() && registry.left_behind(0).is_empty());

        // The same for one a person removed, over a worker that stopped.
        registry.add(Some("Client"), None).unwrap();
        let mut made = registry.made().unwrap();
        made.removed.insert("client".into(), Value::Null);
        write_json(&registry.root().unwrap().join("provisional.json"), &made).unwrap();
        // Before the list said so: it was never removed.
        assert_eq!(registry.removed(), ["client"]);
        assert_eq!(
            registry.finish("client", &Hold::default()).unwrap(),
            Went::Not
        );
        assert!(registry.removed().is_empty());
        assert!(registry.folder("client").unwrap().is_dir());
    }

    /// Root reads and writes whatever the modes say.
    #[cfg(unix)]
    fn root_runs_this() -> bool {
        // SAFETY: no pointer, and it can't fail.
        let root = unsafe { libc::geteuid() } == 0;
        if root {
            eprintln!("skipped: root may write to a folder that takes no writing");
        }
        root
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_goes_only_once_the_list_says_so() {
        use std::os::unix::fs::PermissionsExt;
        if root_runs_this() {
            return;
        }
        let (_folder, registry) = registry();
        let root = registry.root().unwrap().to_path_buf();
        registry.add(Some("Studio"), None).unwrap();
        // The list can't be written.
        let part = root.join(".cut.part");
        std::fs::write(root.join("accounts.x.part"), "").unwrap();
        std::fs::write(&part, "").unwrap();
        let list = std::fs::read(root.join("accounts.json")).unwrap();
        let mode = |mode| std::fs::set_permissions(&root, std::fs::Permissions::from_mode(mode));
        mode(0o500).unwrap();
        let removed = registry.remove("studio", true, &Hold::default());
        mode(0o700).unwrap();
        assert!(removed.is_err());
        assert_eq!(std::fs::read(root.join("accounts.json")).unwrap(), list);
        assert!(root.join("studio").is_dir());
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
        let registry = Registry::new(None, "Antigravity", None, LONG);
        let book = registry.read().unwrap();
        assert_eq!(book.get(DEFAULT).unwrap().name, "Antigravity");
        assert_eq!(code(registry.add(None, None)), "not_supported");
        assert!(registry.hold(DEFAULT).unwrap().is_some());
        assert!(!registry.keep(DEFAULT).unwrap());
    }
}
