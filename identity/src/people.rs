//! `people.json`: who has come in, by the id iii gave them.
//!
//! A person is an issuer and a subject there, the only pair a provider
//! promises to keep. Names and email addresses change and are given to
//! somebody else. The file is this worker's own and not in `state`, where
//! every worker could write itself a person.
//!
//! It is read again for every sign-in, under a lock that other processes see
//! too. It is never made by itself: without a list nobody comes in, because
//! nobody could tell any more who was turned off.
//!
//! A copy kept in memory could let in somebody who was turned off
//! through another instance, and write them back as on.
use std::fs::OpenOptions;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::{IdentityError, codes};
use crate::files;

const VERSION: u32 = 1;
const NO_LIST: &str = "there is no list of people here; whoever runs this computer begins one with identity::people::create";
/// `last_seen_at` is written at most this often.
const SEEN_EVERY_MS: u64 = 3600 * 1000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Person {
    /// iii's own id for the person; it never changes and is never reused.
    pub id: String,
    /// The name the provider gave last. To show, never to decide by.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub issuer: String,
    /// The provider's id for the person.
    pub subject: String,
    /// Off: the person is refused, whatever the provider says.
    pub on: bool,
    /// Milliseconds since 1970.
    pub first_seen_at: u64,
    /// Milliseconds since 1970, to the hour.
    pub last_seen_at: u64,
}

#[derive(Clone, Serialize, Deserialize)]
struct File {
    version: u32,
    people: Vec<Person>,
}

pub struct People {
    path: PathBuf,
    /// A file lock belongs to the process on some systems, so threads need
    /// one of their own.
    turn: Mutex<()>,
}

fn unavailable(path: &Path, why: impl ToString) -> IdentityError {
    let why = why.to_string();
    tracing::error!(path = %path.display(), why, "nobody can sign in until this is fixed");
    IdentityError::new(
        codes::PEOPLE_UNAVAILABLE,
        "the list of people cannot be used; see the identity worker's log",
    )
}

impl People {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            path: data_dir.join("people.json"),
            turn: Mutex::new(()),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Reads the file, runs `change` and writes what it changed. A file that
    /// can't be read is never written over.
    fn with<T>(
        &self,
        change: impl FnOnce(&mut Vec<Person>) -> (T, bool),
    ) -> Result<T, IdentityError> {
        self.locked(|| {
            let mut file = self.read()?;
            let (result, changed) = change(&mut file.people);
            if changed {
                self.write(&file)?;
            }
            Ok(result)
        })
    }

    fn write(&self, file: &File) -> Result<(), IdentityError> {
        let bytes = serde_json::to_vec_pretty(file).expect("people serialize");
        files::write_private(&self.path, &bytes).map_err(|error| unavailable(&self.path, error))
    }

    /// Begins an empty list where there is none.
    pub fn create(&self) -> Result<(), IdentityError> {
        self.locked(|| {
            // Only where there really is nothing: a link that leads nowhere, or
            // a file that can't be looked at, may stand for a list.
            match std::fs::symlink_metadata(&self.path) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => self.write(&File {
                    version: VERSION,
                    people: Vec::new(),
                }),
                Err(error) => Err(unavailable(&self.path, error)),
                Ok(_) => Err(IdentityError::new(
                    codes::INVALID_REQUEST,
                    "there is a list of people already",
                )),
            }
        })
    }

    fn locked<T>(
        &self,
        run: impl FnOnce() -> Result<T, IdentityError>,
    ) -> Result<T, IdentityError> {
        let _turn = self.turn.lock().unwrap_or_else(|held| held.into_inner());
        let failed = |error: io::Error| unavailable(&self.path, error);
        let lock = self.path.with_extension("lock");
        if !lock.exists() {
            files::create_private(&lock, b"").map_err(failed)?;
        }
        let lock = OpenOptions::new().write(true).open(&lock).map_err(failed)?;
        // Until `lock` is dropped.
        lock.lock().map_err(failed)?;
        run()
    }

    fn read(&self) -> Result<File, IdentityError> {
        let bytes = match std::fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                tracing::error!(path = %self.path.display(), "there is no list of people, so nobody can sign in");
                return Err(IdentityError::new(codes::PEOPLE_UNAVAILABLE, NO_LIST));
            }
            Err(error) => return Err(unavailable(&self.path, error)),
        };
        let file: File =
            serde_json::from_slice(&bytes).map_err(|error| unavailable(&self.path, error))?;
        if file.version != VERSION {
            return Err(unavailable(&self.path, "written by another version"));
        }
        files::tighten(&self.path, 0o600).map_err(|error| unavailable(&self.path, error))?;
        Ok(file)
    }

    /// The person behind a checked token, new or known.
    pub fn seen(
        &self,
        issuer: &str,
        subject: &str,
        name: Option<&str>,
        now: u64,
    ) -> Result<Person, IdentityError> {
        self.with(|people| {
            let known = people
                .iter_mut()
                .find(|person| person.issuer == issuer && person.subject == subject);
            let Some(person) = known else {
                let person = Person {
                    id: format!("per_{}", uuid::Uuid::new_v4().simple()),
                    name: name.map(str::to_owned),
                    issuer: issuer.to_owned(),
                    subject: subject.to_owned(),
                    on: true,
                    first_seen_at: now,
                    last_seen_at: now,
                };
                people.push(person.clone());
                return (person, true);
            };
            let renamed = name.is_some() && person.name.as_deref() != name;
            if renamed {
                person.name = name.map(str::to_owned);
            }
            let later = now.saturating_sub(person.last_seen_at) >= SEEN_EVERY_MS;
            if later {
                person.last_seen_at = now;
            }
            (person.clone(), renamed || later)
        })
    }

    /// Whether a list was ever begun here. When in doubt, yes.
    pub fn begun(&self) -> bool {
        files::may_exist(&self.path)
    }

    /// Whether the list has been seen here. When in doubt, no.
    pub fn seen_here(&self) -> bool {
        std::fs::symlink_metadata(&self.path).is_ok()
    }

    /// Whether the person is on the list and not turned off.
    pub fn is_on(&self, id: &str) -> Result<bool, IdentityError> {
        self.with(|people| {
            (
                people.iter().any(|person| person.id == id && person.on),
                false,
            )
        })
    }

    pub fn list(&self) -> Result<Vec<Person>, IdentityError> {
        self.with(|people| (people.clone(), false))
    }

    pub fn set_on(&self, id: &str, on: bool) -> Result<Person, IdentityError> {
        self.with(|people| {
            let Some(person) = people.iter_mut().find(|person| person.id == id) else {
                return (None, false);
            };
            let changed = person.on != on;
            person.on = on;
            (Some(person.clone()), changed)
        })?
        .ok_or_else(|| {
            IdentityError::new(
                codes::PERSON_NOT_FOUND,
                "nobody has this id; identity::people::list names them all",
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "https://a.example";
    const B: &str = "https://b.example";

    fn begun(root: &tempfile::TempDir) -> People {
        let people = People::new(root.path());
        people.create().unwrap();
        people
    }

    #[test]
    fn a_list_is_never_begun_by_itself() {
        let root = tempfile::tempdir().unwrap();
        let people = People::new(root.path());
        let refused = |people: &People| people.seen(A, "1", None, 1).unwrap_err().code;
        assert_eq!(refused(&people), codes::PEOPLE_UNAVAILABLE);
        people.create().unwrap();
        let ada = people.seen(A, "1", None, 1).unwrap().id;
        people.set_on(&ada, false).unwrap();
        // Nobody clears the list by beginning it again.
        assert_eq!(people.create().unwrap_err().code, codes::INVALID_REQUEST);
        assert!(!people.seen(A, "1", None, 1).unwrap().on);
        std::fs::remove_file(people.path()).unwrap();
        assert_eq!(refused(&people), codes::PEOPLE_UNAVAILABLE);
        assert!(!people.path().exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_that_leads_nowhere_is_not_nothing() {
        let root = tempfile::tempdir().unwrap();
        let people = People::new(root.path());
        std::os::unix::fs::symlink(root.path().join("gone"), people.path()).unwrap();
        assert_eq!(people.create().unwrap_err().code, codes::INVALID_REQUEST);
        assert!(!root.path().join("gone").exists());
    }

    #[test]
    fn a_person_is_an_issuer_and_a_subject() {
        let root = tempfile::tempdir().unwrap();
        let people = begun(&root);
        let ada = people.seen(A, "1", Some("Ada"), 10).unwrap();
        assert!(ada.id.starts_with("per_"));
        // The same name elsewhere, or the same subject at another provider,
        // is somebody else.
        assert_ne!(people.seen(A, "2", Some("Ada"), 10).unwrap().id, ada.id);
        assert_ne!(people.seen(B, "1", Some("Ada"), 10).unwrap().id, ada.id);
        // A new name is the same person, after a restart too.
        let people = People::new(root.path());
        let renamed = people.seen(A, "1", Some("Ada L."), 11).unwrap();
        assert_eq!(renamed.id, ada.id);
        assert_eq!(renamed.name.as_deref(), Some("Ada L."));
        assert_eq!(people.list().unwrap().len(), 3);
    }

    #[test]
    fn off_outlives_a_restart() {
        let root = tempfile::tempdir().unwrap();
        let id = begun(&root).seen(A, "1", None, 1).unwrap().id;
        assert!(!People::new(root.path()).set_on(&id, false).unwrap().on);
        let people = People::new(root.path());
        assert!(!people.seen(A, "1", None, 2).unwrap().on);
        assert_eq!(
            people.set_on("per_x", true).unwrap_err().code,
            codes::PERSON_NOT_FOUND
        );
    }

    #[test]
    fn two_lists_of_one_file_agree() {
        let root = tempfile::tempdir().unwrap();
        let (one, two) = (begun(&root), People::new(root.path()));
        let ada = one.seen(A, "1", None, 1).unwrap().id;
        assert_eq!(two.seen(A, "1", None, 1).unwrap().id, ada);
        two.set_on(&ada, false).unwrap();
        // Hours later, so that this one writes too.
        assert!(!one.seen(A, "1", Some("Ada"), SEEN_EVERY_MS * 3).unwrap().on);
        assert!(!two.list().unwrap()[0].on);

        let both = [one, two].map(std::sync::Arc::new);
        std::thread::scope(|scope| {
            for (n, people) in both.iter().cycle().take(8).enumerate() {
                scope.spawn(move || {
                    for i in 0..10 {
                        people.seen(B, &format!("{n}-{i}"), None, 1).unwrap();
                    }
                });
            }
        });
        assert_eq!(both[0].list().unwrap().len(), 81);
    }

    #[test]
    fn a_file_that_cannot_be_read_stops_everybody_and_stays() {
        let root = tempfile::tempdir().unwrap();
        for broken in ["{", r#"{"version":2,"people":[]}"#] {
            let people = People::new(root.path());
            std::fs::write(people.path(), broken).unwrap();
            let error = people.seen(A, "1", None, 1).unwrap_err();
            assert_eq!(error.code, codes::PEOPLE_UNAVAILABLE);
            assert_eq!(std::fs::read_to_string(people.path()).unwrap(), broken);
        }
    }
}
