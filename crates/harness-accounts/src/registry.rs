//! A family's accounts on disk: `<root>/accounts.json` (who they are and
//! which one is the default), one folder per account `<root>/<id>`, and
//! `<root>/provisional.json` (the accounts made for a sign-in that is not
//! done, D108). The built-in account, `default`, keeps its sign-in in the
//! CLI's own folder, which nothing here ever deletes.
//!
//! Two engines on one computer share these files: a change is made under
//! `accounts.lock`, on what the file says then, and renamed into place. A
//! sign-in holds `<id>.signing-in` for its whole life, so another process
//! neither starts one on the same folder nor removes the account.

use std::collections::BTreeMap;
use std::fs::{File, OpenOptions, TryLockError};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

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
    #[serde(default)]
    pub created_at_ms: u64,
    /// What a later version wrote, kept.
    #[serde(flatten)]
    more: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Book {
    version: u32,
    #[serde(default = "builtin_id")]
    pub default: String,
    #[serde(default)]
    pub accounts: Vec<Entry>,
    #[serde(flatten)]
    more: Map<String, Value>,
}

fn builtin_id() -> String {
    DEFAULT.into()
}

impl Book {
    fn new(builtin_name: &str) -> Self {
        let mut book = Self {
            version: 1,
            default: builtin_id(),
            accounts: Vec::new(),
            more: Map::new(),
        };
        book.settle(builtin_name);
        book
    }

    /// The built-in account first and there, ids that can be folders, each
    /// once, and a default that exists, whatever a hand edit wrote.
    fn settle(&mut self, builtin_name: &str) {
        let mut seen = std::collections::BTreeSet::new();
        self.accounts
            .retain(|entry| valid_id(&entry.id) && seen.insert(entry.id.clone()));
        if !seen.contains(DEFAULT) {
            self.accounts.insert(
                0,
                Entry {
                    id: builtin_id(),
                    name: builtin_name.into(),
                    color: COLORS[0].into(),
                    created_at_ms: 0,
                    more: Map::new(),
                },
            );
        }
        self.accounts.sort_by_key(|entry| entry.id != DEFAULT);
        if self.get(&self.default).is_none() {
            self.default = builtin_id();
        }
    }

    pub fn get(&self, id: &str) -> Option<&Entry> {
        self.accounts.iter().find(|entry| entry.id == id)
    }

    fn named(&self, name: &str) -> Option<&Entry> {
        let name = name.to_lowercase();
        self.accounts
            .iter()
            .find(|entry| entry.name.to_lowercase() == name)
    }

    /// "Account <n>": the next number no account has.
    fn next_name(&self) -> String {
        (self.accounts.len() + 1..)
            .map(|n| format!("Account {n}"))
            .find(|name| self.named(name).is_none())
            .expect("an endless range")
    }

    /// The first colour the fewest accounts have.
    fn next_color(&self) -> String {
        let used = |color: &str| self.accounts.iter().filter(|e| e.color == color).count();
        COLORS
            .into_iter()
            .min_by_key(|color| used(color))
            .unwrap_or(COLORS[0])
            .into()
    }
}

/// The accounts made for a sign-in that is not done, since when.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Provisional {
    accounts: BTreeMap<String, u64>,
}

/// A sign-in's hold on its account, over every process of this user on this
/// computer; let go when dropped.
#[derive(Debug)]
pub(crate) struct Hold {
    _file: Option<File>,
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
        let Some(root) = &self.root else {
            return Ok(Book::new(&self.builtin_name));
        };
        match read_json::<Book>(&root.join("accounts.json"))? {
            Some(mut book) => {
                book.settle(&self.builtin_name);
                Ok(book)
            }
            None => Ok(Book::new(&self.builtin_name)),
        }
    }

    /// Change what the file says now and write it. An unreadable file is
    /// refused, never overwritten.
    fn change<T>(
        &self,
        change: impl FnOnce(&mut Book, &mut Provisional) -> Result<T, Refusal>,
    ) -> Result<T, Refusal> {
        let root = self.root()?;
        let _lock = lock(&root.join("accounts.lock"), LOCK_WAIT)?.ok_or_else(|| {
            Refusal::busy("Another iii on this computer is changing the accounts: try again.")
        })?;
        let was = self.read()?;
        let unsettled: Provisional = read_json(&root.join("provisional.json"))?.unwrap_or_default();
        let (mut book, mut provisional) = (
            was.clone(),
            Provisional {
                accounts: unsettled.accounts.clone(),
            },
        );
        let answer = change(&mut book, &mut provisional)?;
        book.settle(&self.builtin_name);
        // First: a crash between the two leaves a folder to clean up, never
        // an account that looks added.
        if provisional.accounts != unsettled.accounts {
            write_json(&root.join("provisional.json"), &provisional)?;
        }
        if book != was {
            write_json(&root.join("accounts.json"), &book)?;
        }
        Ok(answer)
    }

    /// A new account and its folder; `provisional` until [`Self::keep`].
    pub fn add(
        &self,
        name: Option<&str>,
        color: Option<&str>,
        provisional: bool,
    ) -> Result<Entry, Refusal> {
        let root = self.root()?.to_path_buf();
        let name = given(name).map(valid_name).transpose()?;
        let color = given(color).map(valid_color).transpose()?;
        self.change(|book, unsettled| {
            let name = match name {
                Some(name) if book.named(&name).is_some() => return Err(taken(&name)),
                Some(name) => name,
                None => book.next_name(),
            };
            let id = new_id(&name, |id| {
                book.get(id).is_some()
                    || unsettled.accounts.contains_key(id)
                    || std::fs::symlink_metadata(root.join(id)).is_ok()
            });
            private_folder(&root.join(&id))?;
            let entry = Entry {
                id: id.clone(),
                name,
                color: color.unwrap_or_else(|| book.next_color()),
                created_at_ms: now_ms(),
                more: Map::new(),
            };
            if provisional {
                unsettled.accounts.insert(id, entry.created_at_ms);
            }
            book.accounts.push(entry.clone());
            Ok(entry)
        })
    }

    /// Whether anything changed.
    pub fn update(
        &self,
        id: &str,
        name: Option<&str>,
        color: Option<&str>,
    ) -> Result<bool, Refusal> {
        let name = given(name).map(valid_name).transpose()?;
        let color = given(color).map(valid_color).transpose()?;
        self.change(|book, _| {
            if let Some(name) = &name
                && book.named(name).is_some_and(|entry| entry.id != id)
            {
                return Err(taken(name));
            }
            let entry = book.accounts.iter_mut().find(|entry| entry.id == id);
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
        self.change(|book, _| {
            if book.get(id).is_none() {
                return Err(unknown_account(id));
            }
            let moved = book.default != id;
            book.default = id.into();
            Ok(moved)
        })
    }

    /// Take an account off the list, `delete` its folder too. `false`: it
    /// was already gone. The built-in and the default one stay.
    pub fn remove(&self, id: &str, delete: bool) -> Result<bool, Refusal> {
        let root = self.root()?.to_path_buf();
        self.change(|book, unsettled| {
            let Some(entry) = book.get(id) else {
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
            if book.default == id {
                return Err(Refusal::new(
                    "is_default",
                    format!(
                        "{} is the default account: make another one the default first.",
                        entry.name
                    ),
                ));
            }
            if delete {
                delete_folder(&root, id)?;
            }
            let _ = std::fs::remove_file(root.join(format!("{id}.signing-in")));
            book.accounts.retain(|entry| entry.id != id);
            unsettled.accounts.remove(id);
            Ok(true)
        })
    }

    /// Whether the account was made for a sign-in that is not done.
    pub fn is_provisional(&self, id: &str) -> bool {
        let Some(root) = &self.root else {
            return false;
        };
        read_json::<Provisional>(&root.join("provisional.json"))
            .ok()
            .flatten()
            .is_some_and(|unsettled| unsettled.accounts.contains_key(id))
    }

    /// Its sign-in is done: the account stays. Whether it was provisional.
    pub fn keep(&self, id: &str) -> Result<bool, Refusal> {
        if self.root.is_none() || !self.is_provisional(id) {
            return Ok(false);
        }
        self.change(|_, unsettled| Ok(unsettled.accounts.remove(id).is_some()))
    }

    /// The provisional accounts whose sign-in no process runs, held: a worker
    /// that stopped in the middle left them.
    pub fn left_behind(&self) -> Vec<(String, Hold)> {
        let Some(root) = &self.root else {
            return Vec::new();
        };
        let unsettled = read_json::<Provisional>(&root.join("provisional.json"));
        unsettled
            .ok()
            .flatten()
            .unwrap_or_default()
            .accounts
            .into_keys()
            .filter(|id| valid_id(id))
            .filter_map(|id| Some((self.hold(&id).ok()??, id)))
            .map(|(hold, id)| (id, hold))
            .collect()
    }

    /// Remove a provisional account with its folder, also one a crash left
    /// off the list. One made the default meanwhile stays.
    pub fn discard(&self, id: &str) -> Result<(), Refusal> {
        let root = self.root()?.to_path_buf();
        self.change(|book, unsettled| {
            if unsettled.accounts.remove(id).is_none() || book.default == id {
                return Ok(());
            }
            delete_folder(&root, id)?;
            book.accounts.retain(|entry| entry.id != id);
            Ok(())
        })?;
        let _ = std::fs::remove_file(root.join(format!("{id}.signing-in")));
        Ok(())
    }

    /// Hold an account for a sign-in; `None` while another process does.
    pub fn hold(&self, id: &str) -> Result<Option<Hold>, Refusal> {
        let Some(root) = &self.root else {
            return Ok(Some(Hold { _file: None }));
        };
        let file = lock(&root.join(format!("{id}.signing-in")), Duration::ZERO)?;
        Ok(file.map(|file| Hold { _file: Some(file) }))
    }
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
fn delete_folder(root: &Path, id: &str) -> Result<(), Refusal> {
    let folder = root.join(id);
    if !valid_id(id) || id == DEFAULT {
        return Err(failed("Not an account's folder:", &folder, "left as it is"));
    }
    match std::fs::remove_dir_all(&folder) {
        Err(error) if error.kind() != ErrorKind::NotFound => {
            Err(failed("Could not delete", &folder, error))
        }
        _ => Ok(()),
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
        assert_eq!((book.default.as_str(), book.accounts.len()), (DEFAULT, 1));
        assert_eq!(book.accounts[0].name, "Codex");
        assert!(!folder.path().join("accounts").exists());
    }

    #[test]
    fn an_account_is_a_folder_named_once() {
        let (_folder, registry) = registry();
        let first = registry.add(Some(" Estúdio & Cia "), None, false).unwrap();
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
        assert_eq!(registry.add(None, None, false).unwrap().name, "Account 3");
    }

    #[test]
    fn names_and_colours_are_checked() {
        let (_folder, registry) = registry();
        registry.add(Some("Studio"), None, false).unwrap();
        let add = |name: &str, color: Option<&str>| code(registry.add(Some(name), color, false));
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
        registry.add(Some("Studio"), None, false).unwrap();
        assert!(registry.remove("studio", false).unwrap());
        assert!(registry.folder("studio").unwrap().is_dir());
        assert_eq!(
            registry.add(Some("Studio"), None, false).unwrap().id,
            "studio-2"
        );
        assert_eq!(
            registry.add(Some("Global"), None, false).unwrap().id,
            "global-2"
        );
        assert_eq!(
            registry.add(Some("Default"), None, false).unwrap().id,
            "default-2"
        );
        assert_eq!(
            registry.add(Some("日本"), None, false).unwrap().id,
            "account"
        );
        let long = registry
            .add(Some(&"Studio ".repeat(5)), None, false)
            .unwrap();
        assert!(valid_id(&long.id), "{}", long.id);
    }

    #[test]
    fn the_built_in_and_the_default_account_stay() {
        let (_folder, registry) = registry();
        let studio = registry.add(Some("Studio"), None, false).unwrap().id;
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
    fn a_later_versions_fields_stay_and_a_hand_edit_is_settled() {
        let (_folder, registry) = registry();
        registry.add(Some("Studio"), None, false).unwrap();
        let file = registry.root().unwrap().join("accounts.json");
        let text = r#"{"version":1,"default":"nobody","rules":{"mode":"off"},"accounts":[
            {"id":"../etc","name":"Bad","color":"blue"},
            {"id":"studio","name":"Studio","color":"green","tag":"x"}]}"#;
        std::fs::write(&file, text).unwrap();
        registry.update("studio", None, Some("pink")).unwrap();
        let written: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(written["rules"]["mode"], "off");
        assert_eq!(written["default"], DEFAULT);
        let ids: Vec<&str> = written["accounts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, [DEFAULT, "studio"]);
        assert_eq!(written["accounts"][1]["tag"], "x");
    }

    #[test]
    fn an_unreadable_file_is_never_overwritten() {
        let (_folder, registry) = registry();
        registry.add(Some("Studio"), None, false).unwrap();
        let file = registry.root().unwrap().join("accounts.json");
        std::fs::write(&file, "{ half").unwrap();
        assert_eq!(code(registry.read()), "failed");
        assert_eq!(code(registry.add(Some("Client"), None, false)), "failed");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{ half");
    }

    #[test]
    fn a_provisional_account_is_kept_or_goes_with_its_folder() {
        let (_folder, registry) = registry();
        let kept = registry.add(Some("Kept"), None, true).unwrap().id;
        let gone = registry.add(Some("Gone"), None, true).unwrap().id;
        assert!(registry.is_provisional(&kept));
        assert!(registry.keep(&kept).unwrap());
        assert!(!registry.keep(&kept).unwrap());
        registry.discard(&kept).unwrap();
        assert!(registry.read().unwrap().get(&kept).is_some());
        // Another process signs it in.
        let hold = registry.hold(&gone).unwrap().unwrap();
        assert!(registry.hold(&gone).unwrap().is_none());
        assert!(registry.left_behind().is_empty());
        drop(hold);
        let left = registry.left_behind();
        assert_eq!((left.len(), left[0].0.as_str()), (1, gone.as_str()));
        registry.discard(&gone).unwrap();
        assert!(registry.read().unwrap().get(&gone).is_none());
        assert!(!registry.folder(&gone).unwrap().exists());
        assert!(registry.left_behind().is_empty());
    }

    #[test]
    fn two_processes_change_the_accounts_one_after_the_other() {
        let (_folder, registry) = registry();
        std::thread::scope(|scope| {
            for n in 0..8 {
                let registry = registry.clone();
                scope.spawn(move || {
                    registry
                        .add(Some(&format!("Team {n}")), None, false)
                        .unwrap()
                });
            }
        });
        assert_eq!(registry.read().unwrap().accounts.len(), 9);
    }

    #[test]
    fn a_family_of_one_account_writes_nothing() {
        let registry = Registry::new(None, "Antigravity");
        assert_eq!(registry.read().unwrap().accounts[0].name, "Antigravity");
        assert_eq!(code(registry.add(None, None, true)), "not_supported");
        assert!(registry.hold(DEFAULT).unwrap().is_some());
        assert!(!registry.keep(DEFAULT).unwrap());
    }
}
