//! What all of Expo's sources of this computer take in a day together. Each has a
//! limit of its own in the settings. This one is beyond them: a source under a
//! new name, or with a lower price, gets no more minutes.

use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

use super::spent;
use crate::allowed::Allowed;

pub struct Day {
    /// Where every source keeps its count, also one that is in the settings no
    /// more.
    folder: PathBuf,
    allowed: Allowed,
    starting: Mutex<()>,
}

impl Day {
    pub fn new(folder: PathBuf, allowed: Allowed) -> Self {
        Self {
            folder,
            allowed,
            starting: Mutex::default(),
        }
    }

    /// Keep it from the question whether one fits until it is counted.
    pub fn alone(&self) -> MutexGuard<'_, ()> {
        self.starting.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn used(&self) -> Result<u32, String> {
        let files = match std::fs::read_dir(&self.folder) {
            Ok(files) => files,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
            Err(_) => return Err(spent::LOST.into()),
        };
        let mut used = 0_u32;
        for file in files {
            let file = file.map_err(|_| spent::LOST)?;
            let name = file.file_name().to_string_lossy().into_owned();
            if name.ends_with(spent::FILE) {
                // Of a source that is gone from the settings the page has no button.
                let minutes = spent::minutes_in(&file.path()).map_err(|why| {
                    format!(
                        "{why}. If its source is no longer in the settings, whoever is at this \
                         computer looks at expo.dev whether something still runs, and deletes \
                         {name} in this worker's data folder"
                    )
                })?;
                used = used.saturating_add(minutes);
            }
        }
        Ok(used)
    }

    /// Whether one of so many minutes may start.
    pub fn has_room(&self, minutes: u32) -> Result<(), String> {
        let most = self.allowed.expo_minutes()?;
        let used = self.used()?;
        if used.saturating_add(minutes) <= most {
            return Ok(());
        }
        Err(format!(
            "this computer allows {most} minutes of Expo's simulators in 24 hours, all sources \
             together, and {used} of them are used or can still be; one more takes up to {minutes}. \
             The settings can't raise that, only the person at the computer (`devices allow`, see \
             the worker's README)"
        ))
    }
}
