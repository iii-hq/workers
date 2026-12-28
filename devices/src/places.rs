//! A token belongs to one address. After a change of the address it is stored
//! again.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Serialize};

use crate::file;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Place {
    address: String,
    /// When the secret was last stored, as the `secrets` worker tells it.
    /// `None` until it told.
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

    /// Whether the token belongs to `address`, and note it when it is new.
    /// `reference` in the one spelling [`crate::secrets::reference`] gives it.
    pub fn allow(
        &self,
        reference: &str,
        address: &str,
        stored: Option<String>,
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
        let mut refused = false;
        let place = match known.get(reference) {
            None => Place { address, stored },
            Some(before) => {
                let again = matches!((&before.stored, &stored), (Some(a), Some(b)) if a != b);
                refused = before.address != address && !again;
                Place {
                    address: if refused {
                        before.address.clone()
                    } else {
                        address
                    },
                    // A time that is known is not forgotten for one that isn't.
                    stored: if before.stored.is_none() || again {
                        stored
                    } else {
                        before.stored.clone()
                    },
                }
            }
        };
        if known.get(reference) != Some(&place) {
            known.insert(reference.to_string(), place);
            file::write(&self.file, known)
                .map_err(|_| "could not note which address the token is for".to_string())?;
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

    fn at(time: &str) -> Option<String> {
        Some(time.to_string())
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
    fn a_note_that_can_not_be_read_is_an_error() {
        let folder = Folder::new("damaged");
        assert!(folder.places().allow("secret://A", MAC, at("1")).is_ok());
        std::fs::write(folder.0.join("places.json"), "{\"secret").unwrap();
        assert!(folder.places().allow("secret://A", MAC, at("1")).is_err());
    }
}
