//! The list of browser profiles: sets of sign-ins of their own, such as
//! "Work" and "Private". "Default" always exists and is the folder the browser
//! had before there were others. The rest are kept in `profiles.json` under
//! `data_dir`, each with a folder named by a generated id, never by its name.
//!
//! This module knows names and rules only; `session/profiles.rs` runs the
//! browsers and deletes what is on disk.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const DEFAULT_ID: &str = "default";
pub const DEFAULT_NAME: &str = "Default";
/// How many profiles there may be beside "Default".
pub const MAX_PROFILES: usize = 24;
pub const MAX_NAME_CHARS: usize = 48;
const INCOGNITO_NAME: &str = "Incognito";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    pub id: String,
    pub name: String,
    /// Whether agents may open tabs in it and use them.
    #[serde(default = "yes")]
    pub agents: bool,
    #[serde(default)]
    pub created_ms: i64,
}

impl Profile {
    pub fn is_default(&self) -> bool {
        self.id == DEFAULT_ID
    }
}

/// The profile a tab is in, as viewers and callers are told.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TabProfile {
    pub id: String,
    /// Absent when the profile is gone: the tab then opens no more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

fn yes() -> bool {
    true
}

/// What `profiles.json` holds.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Store {
    /// `agents` of the default profile, which has no entry of its own.
    #[serde(default = "yes")]
    default_agents: bool,
    #[serde(default)]
    profiles: Vec<Profile>,
}

impl Default for Store {
    fn default() -> Self {
        Self {
            default_agents: true,
            profiles: Vec::new(),
        }
    }
}

/// Whether a folder of a profile is in `folders`.
fn any_folder(folders: &Path) -> std::io::Result<bool> {
    let entries = match std::fs::read_dir(folders) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        entries => entries?,
    };
    for entry in entries {
        if entry?.path().is_dir() {
            return Ok(true);
        }
    }
    Ok(false)
}

impl Store {
    /// Without a file there are no profiles yet, unless there are `folders` of
    /// some: then it is lost, and nobody knows any more what it said.
    fn read(path: &Path, folders: &Path) -> Result<Self, String> {
        let raw = match std::fs::read_to_string(path) {
            Ok(raw) => raw,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return match any_folder(folders) {
                    Ok(false) => Ok(Self::default()),
                    Ok(true) => Err(format!(
                        "it is missing, and {} has folders of profiles; put the file back, or \
                         move the folders away to start anew",
                        folders.display()
                    )),
                    Err(e) => Err(e.to_string()),
                };
            }
            Err(e) => return Err(e.to_string()),
        };
        let store: Self = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
        // An id is a folder's name: one that leads elsewhere is not followed.
        match store.profiles.iter().find(|p| !valid_id(&p.id)) {
            Some(bad) => Err(format!("{:?} is not the id of a profile", bad.id)),
            None => Ok(store),
        }
    }

    fn default_profile(&self) -> Profile {
        default_profile(self.default_agents)
    }

    fn entry(&mut self, id: &str) -> Result<&mut Profile, String> {
        self.profiles
            .iter_mut()
            .find(|p| p.id == id)
            .ok_or_else(|| "that browser profile is gone".to_string())
    }

    /// `name` as it is kept, when it may be `id`'s.
    fn check_name(&self, name: &str, id: Option<&str>) -> Result<String, String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("a browser profile needs a name".to_string());
        }
        if name.chars().count() > MAX_NAME_CHARS {
            return Err(format!(
                "a browser profile's name has at most {MAX_NAME_CHARS} characters"
            ));
        }
        if name.chars().any(char::is_control) {
            return Err("a browser profile's name is one line of plain text".to_string());
        }
        if same_name(name, INCOGNITO_NAME) {
            return Err(
                "\"Incognito\" is no name for a browser profile: incognito tabs keep nothing"
                    .to_string(),
            );
        }
        let taken = same_name(name, DEFAULT_NAME)
            || self
                .profiles
                .iter()
                .any(|p| Some(p.id.as_str()) != id && same_name(&p.name, name));
        if taken {
            return Err(format!("there already is a browser profile \"{name}\""));
        }
        Ok(name.to_string())
    }
}

fn default_profile(agents: bool) -> Profile {
    Profile {
        id: DEFAULT_ID.to_string(),
        name: DEFAULT_NAME.to_string(),
        agents,
        created_ms: 0,
    }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id != DEFAULT_ID
        && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

fn same_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// The list, and where it is kept.
pub struct Profiles {
    path: PathBuf,
    /// Why `profiles.json` could not be read, when it could not. Nothing is
    /// written over it then: what it says may still be saved by hand.
    store: Mutex<Result<Store, String>>,
}

impl Profiles {
    /// The list at `path`; `folders` is where the profiles' folders are.
    pub fn load(path: PathBuf, folders: &Path) -> Self {
        let store = Store::read(&path, folders);
        if let Err(error) = &store {
            tracing::warn!(
                path = %path.display(),
                error,
                "the list of browser profiles is unreadable; only the default one is open, and \
                 only to people"
            );
        }
        Self {
            path,
            store: Mutex::new(store),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Result<Store, String>> {
        self.store.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn unreadable(&self, error: &str) -> String {
        format!(
            "the list of browser profiles ({}) cannot be read: {error}",
            self.path.display()
        )
    }

    /// Every profile, "Default" first, and why the others are missing when the
    /// list cannot be read. It is not known then which ones agents may use, so
    /// the default one is closed to them.
    pub fn all(&self) -> (Vec<Profile>, Option<String>) {
        match &*self.lock() {
            Ok(store) => {
                let mut all = vec![store.default_profile()];
                all.extend(store.profiles.iter().cloned());
                (all, None)
            }
            Err(error) => (vec![default_profile(false)], Some(self.unreadable(error))),
        }
    }

    /// The profile with this id; `None` when it is gone.
    pub fn get(&self, id: &str) -> Result<Option<Profile>, String> {
        self.pick(id, |p| p.id == id)
    }

    /// The profile a caller named, by its id or by its name in any case.
    pub fn find(&self, wanted: &str) -> Result<Option<Profile>, String> {
        let wanted = wanted.trim();
        if same_name(wanted, DEFAULT_NAME) {
            return self.get(DEFAULT_ID);
        }
        Ok(match self.get(wanted)? {
            Some(found) => Some(found),
            None => self.pick(wanted, |p| same_name(&p.name, wanted))?,
        })
    }

    fn pick(&self, id: &str, fits: impl Fn(&Profile) -> bool) -> Result<Option<Profile>, String> {
        let (all, unreadable) = self.all();
        match (all.into_iter().find(|p| fits(p)), unreadable) {
            (Some(found), _) => Ok(Some(found)),
            (None, Some(error)) if id != DEFAULT_ID => Err(error),
            (None, _) => Ok(None),
        }
    }

    /// Whether agents may use the profile. Not one that is gone or unreadable.
    pub fn open_to_agents(&self, id: &str) -> bool {
        matches!(self.get(id), Ok(Some(profile)) if profile.agents)
    }

    pub fn create(&self, name: &str, agents: bool, now_ms: i64) -> Result<Profile, String> {
        self.change(|store| {
            let name = store.check_name(name, None)?;
            if store.profiles.len() >= MAX_PROFILES {
                return Err(format!(
                    "there are {MAX_PROFILES} browser profiles already, which is the most; remove \
                     one first"
                ));
            }
            let profile = Profile {
                id: uuid::Uuid::new_v4().simple().to_string(),
                name,
                agents,
                created_ms: now_ms,
            };
            store.profiles.push(profile.clone());
            Ok(profile)
        })
    }

    pub fn rename(&self, id: &str, name: &str) -> Result<Profile, String> {
        if id == DEFAULT_ID {
            return Err("the default browser profile keeps its name".to_string());
        }
        self.change(|store| {
            let name = store.check_name(name, Some(id))?;
            let profile = store.entry(id)?;
            profile.name = name;
            Ok(profile.clone())
        })
    }

    pub fn set_agents(&self, id: &str, agents: bool) -> Result<Profile, String> {
        self.change(|store| {
            if id == DEFAULT_ID {
                store.default_agents = agents;
                return Ok(store.default_profile());
            }
            let profile = store.entry(id)?;
            profile.agents = agents;
            Ok(profile.clone())
        })
    }

    /// Take a profile off the list. Its data has to be gone already.
    pub fn forget(&self, id: &str) -> Result<(), String> {
        self.change(|store| {
            store.profiles.retain(|p| p.id != id);
            Ok(())
        })
    }

    /// Change the list on disk, then in memory: what could not be saved did
    /// not happen.
    fn change<T>(&self, change: impl FnOnce(&mut Store) -> Result<T, String>) -> Result<T, String> {
        let mut current = self.lock();
        let mut next = match &*current {
            Ok(store) => store.clone(),
            Err(error) => return Err(self.unreadable(error)),
        };
        let done = change(&mut next)?;
        self.save(&next)
            .map_err(|e| format!("the list of browser profiles could not be saved: {e}"))?;
        *current = Ok(next);
        Ok(done)
    }

    fn save(&self, store: &Store) -> std::io::Result<()> {
        if let Some(dir) = self.path.parent() {
            crate::profile::create_private_dir(dir)?;
        }
        let next = self.path.with_extension("json.tmp");
        crate::profile::write_private(&next, &serde_json::to_vec_pretty(store)?)?;
        std::fs::rename(&next, &self.path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            Self(std::env::temp_dir().join(format!("browser-profiles-{}", uuid::Uuid::new_v4())))
        }

        fn list(&self) -> Profiles {
            Profiles::load(self.0.join("profiles.json"), &self.0.join("own-profiles"))
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn names(list: &Profiles) -> Vec<String> {
        list.all().0.into_iter().map(|p| p.name).collect()
    }

    #[test]
    fn default_is_always_there_and_open_to_agents() {
        let scratch = Scratch::new();
        let list = scratch.list();
        assert_eq!(names(&list), ["Default"]);
        assert!(list.open_to_agents(DEFAULT_ID));
        assert!(list.rename(DEFAULT_ID, "Mine").is_err());
    }

    #[test]
    fn a_profile_is_there_after_a_restart_under_the_same_id() {
        let scratch = Scratch::new();
        let list = scratch.list();
        let work = list.create("  Work ", true, 7).unwrap();
        assert_eq!(work.name, "Work");
        assert!(!work.id.contains("Work"));
        list.rename(&work.id, "Office").unwrap();
        list.set_agents(&work.id, false).unwrap();
        list.set_agents(DEFAULT_ID, false).unwrap();

        let again = scratch.list();
        let office = again.find("OFFICE").unwrap().unwrap();
        assert_eq!((office.id.as_str(), office.agents), (&*work.id, false));
        assert_eq!(again.get(&work.id).unwrap(), Some(office));
        assert!(!again.open_to_agents(DEFAULT_ID));
        again.forget(&work.id).unwrap();
        assert_eq!(names(&scratch.list()), ["Default"]);
        assert!(!again.open_to_agents(&work.id), "one that is gone");
    }

    #[test]
    fn names_are_short_plain_and_used_once() {
        let scratch = Scratch::new();
        let list = scratch.list();
        let work = list.create("Work", true, 0).unwrap();
        for refused in [
            "",
            "   ",
            "work",
            " WORK ",
            "default",
            "incognito",
            "two\nlines",
            &"x".repeat(49),
        ] {
            assert!(list.create(refused, true, 0).is_err(), "{refused:?}");
        }
        // Counted in characters, not in bytes.
        list.create(&"ä".repeat(48), true, 0).unwrap();
        list.create("Ünal", true, 0).unwrap();
        assert!(list.create("üNAL", true, 0).is_err());
        // Its own name in another case is no clash.
        assert_eq!(list.rename(&work.id, "WORK").unwrap().name, "WORK");
        assert!(list.rename(&work.id, "ünal").is_err());
    }

    #[test]
    fn there_are_at_most_twenty_four() {
        let scratch = Scratch::new();
        let list = scratch.list();
        for n in 0..MAX_PROFILES {
            list.create(&format!("P{n}"), true, 0).unwrap();
        }
        let error = list.create("One more", true, 0).unwrap_err();
        assert!(error.contains("24"), "{error}");
        assert_eq!(list.all().0.len(), 25);
    }

    #[test]
    fn an_unreadable_list_is_left_alone_and_closes_everything_to_agents() {
        for content in [
            "{ not json",
            r#"{"profiles":[{"id":"../../elsewhere","name":"X"}]}"#,
            r#"{"profiles":[{"id":"default","name":"X"}]}"#,
        ] {
            let scratch = Scratch::new();
            std::fs::create_dir_all(&scratch.0).unwrap();
            let path = scratch.0.join("profiles.json");
            std::fs::write(&path, content).unwrap();
            let list = scratch.list();
            let (all, error) = list.all();
            assert_eq!(all.len(), 1);
            assert!(error.is_some());
            assert!(list.get(DEFAULT_ID).unwrap().is_some());
            assert!(!list.open_to_agents(DEFAULT_ID));
            assert!(list.get("a1").is_err(), "not known to be gone");
            assert!(list.create("Work", true, 0).is_err());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), content);
        }
    }

    #[test]
    fn a_missing_list_is_a_new_one_only_without_folders_of_profiles() {
        let scratch = Scratch::new();
        let folders = scratch.0.join("own-profiles");
        std::fs::create_dir_all(&folders).unwrap();
        std::fs::write(folders.join("no folder"), "").unwrap();
        assert!(scratch.list().open_to_agents(DEFAULT_ID), "none yet");

        std::fs::create_dir(folders.join("a1")).unwrap();
        let list = scratch.list();
        let (all, error) = list.all();
        assert_eq!(all.len(), 1);
        assert!(error.unwrap().contains("it is missing"));
        assert!(!list.open_to_agents(DEFAULT_ID));
        assert!(list.create("Work", true, 0).is_err());
        assert!(!scratch.0.join("profiles.json").exists());

        // Put back, everything is as it was.
        std::fs::write(
            scratch.0.join("profiles.json"),
            r#"{"profiles":[{"id":"a1","name":"Work"}]}"#,
        )
        .unwrap();
        assert_eq!(names(&scratch.list()), ["Default", "Work"]);
    }

    #[cfg(unix)]
    #[test]
    fn the_list_is_the_users_alone() {
        use std::os::unix::fs::PermissionsExt;
        let scratch = Scratch::new();
        scratch.list().create("Work", true, 0).unwrap();
        let mode = std::fs::metadata(scratch.0.join("profiles.json"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}
