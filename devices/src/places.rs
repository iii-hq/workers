//! A token belongs to one address. After a change of the address it is stored
//! again: nothing else that happens to the secret lets it go there.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Serialize};

use crate::file;
use crate::secrets::Change;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Place {
    address: String,
    /// When the secret last changed while it was used there, as the `secrets`
    /// worker tells it. `None` until it told.
    stored: Option<String>,
}

pub struct Places {
    /// By the secret's reference. `None` when the file can't be read.
    known: Mutex<Option<HashMap<String, Place>>>,
    file: PathBuf,
}

impl Places {
    pub fn new(file: PathBuf) -> Self {
        let known = file::read(&file).map(Option::unwrap_or_default).ok();
        Self {
            known: Mutex::new(known),
            file,
        }
    }

    /// Whether the token belongs to `address`, and note it when it is new: what
    /// isn't on the disk doesn't count. `reference` in the one spelling
    /// [`crate::secrets::reference`] gives it, `change` its latest.
    pub fn allow(
        &self,
        reference: &str,
        address: &str,
        change: Option<Change>,
    ) -> Result<(), String> {
        let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(known) = known.as_mut() else {
            return Err(format!(
                "the note of which address each token is for can't be read; look at {}, or remove \
                 it and store the tokens again",
                self.file.display()
            ));
        };
        let address = address.trim().trim_end_matches('/').to_string();
        let (at, stored) = change.map_or((None, None), |c| (Some(c.at), c.stored));
        let mut refused = false;
        let place = match known.get(reference) {
            None => Place {
                address,
                stored: at,
            },
            Some(before) => {
                // Its value was stored since, and not only who may read it changed.
                let again = before.stored.is_some() && stored > before.stored;
                refused = before.address != address && !again;
                if refused {
                    Place {
                        address: before.address.clone(),
                        stored: before.stored.clone().or(at),
                    }
                } else {
                    // A time that is known is not forgotten for one that isn't.
                    Place {
                        address,
                        stored: at.max(before.stored.clone()),
                    }
                }
            }
        };
        if known.get(reference) != Some(&place) {
            let mut new = known.clone();
            new.insert(reference.to_string(), place);
            file::write(&self.file, &new)
                .map_err(|_| "could not note which address the token is for".to_string())?;
            *known = new;
        }
        if refused {
            return Err(
                "its address changed, and the token was given for the one before; store the token \
                 again to use it there"
                    .into(),
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAC: &str = "https://mac.example.com";
    const OTHER: &str = "https://other.example.com";

    /// Its value was stored at that time.
    fn at(time: &str) -> Option<Change> {
        Some(Change {
            at: time.to_string(),
            stored: Some(time.to_string()),
        })
    }

    /// Something else about it changed then, as who may read it.
    fn touched(time: &str) -> Option<Change> {
        at(time).map(|change| Change {
            stored: None,
            ..change
        })
    }

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let name = format!("devices-places-{name}-{}", std::process::id());
            Self(std::env::temp_dir().join(name))
        }

        fn places(&self) -> Places {
            Places::new(self.0.join("places.json"))
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_token_belongs_to_one_address_until_it_is_stored_again() {
        let folder = Folder::new("again");
        let places = folder.places();
        let same = format!("{MAC}/ ");
        assert!(places.allow("secret://A", MAC, at("1")).is_ok());
        assert!(places.allow("secret://A", &same, at("1")).is_ok());
        assert!(places.allow("secret://A", OTHER, at("1")).is_err());
        // A restart doesn't forget it.
        let places = folder.places();
        assert!(places.allow("secret://A", OTHER, at("1")).is_err());
        assert!(places.allow("secret://B", OTHER, at("1")).is_ok());
        assert!(places.allow("secret://A", OTHER, at("2")).is_ok());
        assert!(places.allow("secret://A", MAC, at("2")).is_err());
    }

    #[test]
    fn the_time_it_was_stored_is_kept_when_it_is_not_told() {
        let folder = Folder::new("unknown");
        let places = folder.places();
        // The time was known, and once it wasn't told.
        assert!(places.allow("secret://A", MAC, at("1")).is_ok());
        assert!(places.allow("secret://A", MAC, None).is_ok());
        assert!(places.allow("secret://A", OTHER, None).is_err());
        assert!(places.allow("secret://A", OTHER, at("1")).is_err());
        // It wasn't known at first: the refusal learns it, and stands.
        assert!(places.allow("secret://B", MAC, None).is_ok());
        assert!(places.allow("secret://B", OTHER, at("1")).is_err());
        assert!(places.allow("secret://B", OTHER, at("1")).is_err());
        assert!(places.allow("secret://B", MAC, at("1")).is_ok());
        assert!(places.allow("secret://B", OTHER, at("2")).is_ok());
    }

    #[test]
    fn only_storing_it_again_lets_a_token_go_elsewhere() {
        let folder = Folder::new("touched");
        let places = folder.places();
        assert!(places.allow("secret://A", MAC, touched("1")).is_ok());
        // Who may read it changed, before and after the address did.
        assert!(places.allow("secret://A", MAC, touched("2")).is_ok());
        assert!(places.allow("secret://A", OTHER, touched("2")).is_err());
        assert!(places.allow("secret://A", OTHER, touched("3")).is_err());
        assert!(places.allow("secret://A", MAC, touched("3")).is_ok());
        // Stored before the address changed: that was for the one before.
        assert!(places.allow("secret://A", MAC, at("4")).is_ok());
        assert!(places.allow("secret://A", OTHER, at("4")).is_err());
        assert!(places.allow("secret://A", OTHER, at("2")).is_err());
        assert!(places.allow("secret://A", OTHER, at("5")).is_ok());
        assert!(places.allow("secret://A", MAC, touched("6")).is_err());
        // Stored again, and then given to another reader.
        let both = Change {
            at: "8".into(),
            stored: Some("7".into()),
        };
        assert!(places.allow("secret://A", MAC, Some(both.clone())).is_ok());
        assert!(places.allow("secret://A", OTHER, Some(both)).is_err());
    }

    #[test]
    fn an_address_that_can_not_be_noted_is_not_allowed_the_next_time_either() {
        let folder = Folder::new("full");
        let places = folder.places();
        // A file where its folder would be.
        std::fs::write(&folder.0, "").unwrap();
        for _ in 0..2 {
            let why = places.allow("secret://A", MAC, at("1")).unwrap_err();
            assert!(why.contains("could not note"), "{why}");
        }
        std::fs::remove_file(&folder.0).unwrap();
        places.allow("secret://A", MAC, at("1")).unwrap();
        let places = folder.places();
        // The same when it was stored again for another one.
        std::fs::remove_dir_all(&folder.0).unwrap();
        std::fs::write(&folder.0, "").unwrap();
        for _ in 0..2 {
            assert!(places.allow("secret://A", OTHER, at("2")).is_err());
        }
        std::fs::remove_file(&folder.0).unwrap();
        assert!(places.allow("secret://A", MAC, at("1")).is_ok());
        assert!(places.allow("secret://A", OTHER, at("1")).is_err());
    }

    #[test]
    fn a_note_that_can_not_be_read_is_an_error() {
        let folder = Folder::new("damaged");
        assert!(folder.places().allow("secret://A", MAC, at("1")).is_ok());
        std::fs::write(folder.0.join("places.json"), "{\"secret").unwrap();
        assert!(folder.places().allow("secret://A", MAC, at("1")).is_err());
    }
}
