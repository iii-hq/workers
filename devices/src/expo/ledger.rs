//! The sessions that may run at Expo and cost money, each written down before
//! Expo is asked for it.
//!
//! `leases` knows who wants a device, and gives back what nobody wants. It
//! can't know what is here: the project a session was started under, Expo's id
//! for it, and that one may run although its start seemed to fail.

use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::file;
use crate::models::Platform;

/// Expo lists a session within seconds. One whose start nobody answered for,
/// and which isn't listed after this long, takes no place any more.
pub const UNCERTAIN_FOR: Duration = Duration::from_secs(5 * 60);
/// After this long Expo has ended it by itself, even if it waited in line
/// first. One that isn't listed then is forgotten.
pub const MAY_RUN_FOR: Duration = Duration::from_secs(180 * 60);
/// And after this long also one that Expo couldn't be asked about.
pub const NOTED_FOR: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// What this worker calls the lease.
    pub lease: String,
    /// What the session is called at Expo.
    pub name: String,
    pub project: String,
    pub platform: Platform,
    pub asked_ms: u64,
    /// When Expo ends it by itself.
    pub max_minutes: u32,
    /// Expo's id for it, once it is known.
    #[serde(default)]
    pub session: Option<String>,
    /// Expo said no: most likely nothing runs, but it is looked for.
    #[serde(default)]
    pub refused: bool,
    /// Expo doesn't list it, and would by now.
    #[serde(default)]
    pub ruled_out: bool,
    /// Expo said that it doesn't run. Kept for a day all the same: the count of
    /// what a day costs is compared with it.
    #[serde(default)]
    pub over: bool,
}

pub fn now_ms() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.unwrap_or_default().as_millis() as u64
}

impl Entry {
    /// A clock that was set back makes it no older.
    pub fn age(&self) -> Duration {
        Duration::from_millis(now_ms().saturating_sub(self.asked_ms))
    }

    /// Whether it has to be taken for one that runs.
    fn may_run(&self) -> bool {
        let known = self.session.is_some();
        !self.refused && !self.over && (known || (!self.ruled_out && self.age() < MAY_RUN_FOR))
    }
}

pub struct Ledger {
    file: PathBuf,
    /// One change at a time.
    changing: Mutex<()>,
}

impl Ledger {
    pub fn new(file: PathBuf) -> Self {
        Self {
            file,
            changing: Mutex::default(),
        }
    }

    /// Those that aren't over. When that can't be told it is an error, and never
    /// an empty list.
    pub fn entries(&self) -> Result<Vec<Entry>, String> {
        let mut entries = self.of_a_day()?;
        entries.retain(|entry| !entry.over);
        Ok(entries)
    }

    /// All that were started in the last 24 hours.
    pub fn of_a_day(&self) -> Result<Vec<Entry>, String> {
        let entries: Option<Vec<Entry>> = file::read(&self.file).map_err(|_| {
            "it can't be told any more which Expo simulators may run, so nothing starts there; the \
             person can look at expo.dev, and start the count again on the Devices page"
                .to_string()
        })?;
        let mut entries = entries.unwrap_or_default();
        entries.retain(|entry| entry.age() < NOTED_FOR);
        Ok(entries)
    }

    pub fn entry(&self, lease: &str) -> Result<Option<Entry>, String> {
        let entries = self.entries()?;
        Ok(entries.into_iter().find(|entry| entry.lease == lease))
    }

    fn change<T>(
        &self,
        change: impl FnOnce(&mut Vec<Entry>) -> Result<T, String>,
    ) -> Result<T, String> {
        let _alone = self.changing.lock().unwrap_or_else(PoisonError::into_inner);
        let mut entries = self.of_a_day()?;
        let answer = change(&mut entries)?;
        file::write(&self.file, &entries)
            .map_err(|_| "could not note which Expo simulators may run".to_string())?;
        Ok(answer)
    }

    /// Note a session that Expo is about to be asked for, if there is room for
    /// one more. What can't be noted is not to be started.
    pub fn begin(&self, entry: Entry, at_once: usize) -> Result<(), String> {
        self.change(|entries| {
            if entries.iter().any(|e| e.lease == entry.lease) {
                return Err("this one was asked for already".into());
            }
            let running = entries.iter().filter(|e| e.may_run()).count();
            if running >= at_once {
                return Err(format!(
                    "{running} of this source's simulators may be running, as many as it may have; \
                     close one, or wait until Expo says that a closed one stopped"
                ));
            }
            entries.push(entry);
            Ok(())
        })
    }

    /// Something new about one that is noted.
    fn note(&self, lease: &str, what: impl FnOnce(&mut Entry)) -> Result<(), String> {
        self.change(|entries| {
            if let Some(entry) = (entries.iter_mut()).find(|e| e.lease == lease && !e.over) {
                what(entry);
            }
            Ok(())
        })
    }

    pub fn found(&self, lease: &str, session: &str) -> Result<(), String> {
        self.note(lease, |entry| {
            entry.session = Some(session.to_string());
            // Expo has it after all, whatever it said before.
            (entry.refused, entry.ruled_out) = (false, false);
        })
    }

    pub fn refuse(&self, lease: &str) -> Result<(), String> {
        self.note(lease, |entry| entry.refused = true)
    }

    pub fn rule_out(&self, lease: &str) -> Result<(), String> {
        self.note(lease, |entry| entry.ruled_out = true)
    }

    /// Expo said that it doesn't run.
    pub fn forget(&self, lease: &str) -> Result<(), String> {
        self.note(lease, |entry| entry.over = true)
    }

    /// For a person who looked at Expo that nothing runs there: begin anew, if it
    /// can't be read.
    pub fn start_over(&self) -> Result<(), String> {
        let _alone = self.changing.lock().unwrap_or_else(PoisonError::into_inner);
        if self.of_a_day().is_ok() {
            return Ok(());
        }
        file::write(&self.file, &Vec::<Entry>::new())
            .map_err(|_| "could not note which Expo simulators may run".into())
    }

    /// The leases of those that have to be taken for running.
    pub fn may_run(&self) -> Result<Vec<String>, String> {
        let entries = self.entries()?.into_iter();
        Ok(entries.filter(Entry::may_run).map(|e| e.lease).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let name = format!("devices-ledger-{name}-{}", std::process::id());
            Self(std::env::temp_dir().join(name))
        }

        fn ledger(&self) -> Ledger {
            Ledger::new(self.0.join("expo.json"))
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn entry(lease: &str, minutes_ago: u64) -> Entry {
        Entry {
            lease: lease.into(),
            name: format!("iii · Expo · {lease}"),
            project: "p".into(),
            platform: Platform::Ios,
            asked_ms: now_ms() - minutes_ago * 60_000,
            max_minutes: 30,
            session: None,
            refused: false,
            ruled_out: false,
            over: false,
        }
    }

    #[test]
    fn what_may_run_takes_a_place_until_expo_says_otherwise() {
        let folder = Folder::new("places");
        let ledger = folder.ledger();
        ledger.begin(entry("a", 0), 2).unwrap();
        ledger.begin(entry("b", 0), 2).unwrap();
        assert!(ledger.begin(entry("c", 0), 2).is_err());
        assert!(ledger.begin(entry("a", 0), 9).is_err(), "never twice");
        ledger.refuse("a").unwrap();
        ledger.begin(entry("c", 0), 2).unwrap();
        // It was there after all.
        ledger.found("a", "session-1").unwrap();
        assert_eq!(folder.ledger().may_run().unwrap(), ["a", "b", "c"]);
        ledger.rule_out("b").unwrap();
        ledger.forget("c").unwrap();
        assert_eq!(folder.ledger().may_run().unwrap(), ["a"]);
        assert_eq!(folder.ledger().entries().unwrap().len(), 2);
        // What is over is still known to have been started.
        assert_eq!(folder.ledger().of_a_day().unwrap().len(), 3);
        assert!(ledger.entry("c").unwrap().is_none());
        assert!(ledger.begin(entry("c", 0), 9).is_err(), "nor twice");
    }

    #[test]
    fn time_ends_what_nobody_answers_for() {
        let folder = Folder::new("time");
        let ledger = folder.ledger();
        ledger.begin(entry("hours", 181), 9).unwrap();
        ledger.begin(entry("known", 181), 9).unwrap();
        ledger.found("known", "session-1").unwrap();
        ledger.begin(entry("day", 24 * 60 + 1), 9).unwrap();
        assert_eq!(ledger.may_run().unwrap(), ["known"]);
        assert!(ledger.entry("hours").unwrap().is_some());
        assert!(ledger.entry("day").unwrap().is_none());
    }

    #[test]
    fn a_note_that_can_not_be_read_starts_nothing() {
        let folder = Folder::new("damaged");
        folder.ledger().begin(entry("a", 0), 2).unwrap();
        std::fs::write(folder.0.join("expo.json"), "[{").unwrap();
        assert!(folder.ledger().begin(entry("b", 0), 2).is_err());
        let why = folder.ledger().may_run().unwrap_err();
        assert!(
            !why.contains("expo.json") && !why.contains("remove"),
            "{why}"
        );
        folder.ledger().start_over().unwrap();
        assert!(folder.ledger().may_run().unwrap().is_empty());
        folder.ledger().begin(entry("b", 0), 2).unwrap();
        folder.ledger().start_over().unwrap();
        assert_eq!(folder.ledger().may_run().unwrap(), ["b"], "it can be read");
    }
}
