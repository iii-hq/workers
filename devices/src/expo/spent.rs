//! What a source may cost in a day, whoever starts something there: each start is
//! counted before it is asked for, with all it can cost. What it didn't use is
//! given back once it is over.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Serialize};

use super::ledger::{Ledger, now_ms};
use crate::config::dollars;
use crate::file;

/// How the file of a source's count ends.
pub(super) const FILE: &str = "_spent.json";
pub(super) const LOST: &str = "it can't be told any more what was spent at Expo today, so nothing starts there; \
                    the person can start the count again on the Devices page";
const DAY_MS: u64 = 24 * 60 * 60 * 1000;

/// What one costs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Price {
    pub cents_per_minute: u32,
    pub minutes: u32,
}

impl Price {
    pub fn cents(self) -> u32 {
        self.cents_per_minute.saturating_mul(self.minutes)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Start {
    lease: String,
    at_ms: u64,
    price: Price,
}

/// The starts of the last 24 hours in a file, `None` when it isn't there.
fn starts_in(file: &Path) -> Result<Option<Vec<Start>>, String> {
    let starts: Option<Vec<Start>> = file::read(file).map_err(|_| LOST.to_string())?;
    Ok(starts.map(|mut starts| {
        // A clock that was set back makes none older.
        starts.retain(|start| now_ms().saturating_sub(start.at_ms) < DAY_MS);
        starts
    }))
}

/// The minutes they took, or can still take.
pub(super) fn minutes_in(file: &Path) -> Result<u32, String> {
    let starts = starts_in(file)?.unwrap_or_default();
    let minutes = starts.iter().map(|start| start.price.minutes);
    Ok(minutes.fold(0, u32::saturating_add))
}

pub struct Spent {
    file: PathBuf,
    /// One change at a time.
    changing: Mutex<()>,
}

impl Spent {
    pub fn new(file: PathBuf) -> Self {
        Self {
            file,
            changing: Mutex::default(),
        }
    }

    /// The starts of the last 24 hours. When they can't be told, nothing starts:
    /// none at all is only believed while `ledger` knows of none either.
    fn read(&self, ledger: &Ledger) -> Result<Vec<Start>, String> {
        match starts_in(&self.file)? {
            Some(starts) => Ok(starts),
            None if ledger.of_a_day()?.is_empty() => Ok(Vec::new()),
            None => Err(LOST.to_string()),
        }
    }

    fn write(&self, starts: &[Start]) -> Result<(), String> {
        file::write(&self.file, &starts)
            .map_err(|_| "could not note what is spent at Expo, so nothing starts there".into())
    }

    fn fits(starts: &[Start], price: Price, most: u32) -> Result<(), String> {
        let spent = starts.iter().map(|s| s.price.cents());
        let spent = spent.fold(0, u32::saturating_add);
        if spent.saturating_add(price.cents()) <= most {
            return Ok(());
        }
        Err(format!(
            "this source may cost {} in 24 hours, and {} of it are spent or can still be; one more \
             costs up to {}. The limit is max_cents_per_day in the settings",
            dollars(most),
            dollars(spent),
            dollars(price.cents())
        ))
    }

    /// Whether one more may start.
    pub fn has_room(&self, price: Price, most: u32, ledger: &Ledger) -> Result<(), String> {
        Self::fits(&self.read(ledger)?, price, most)
    }

    pub fn is_lost(&self, ledger: &Ledger) -> bool {
        self.read(ledger).is_err()
    }

    /// Count again from what `ledger` knows, each with all it could cost, if the
    /// count is lost. One that can be read isn't put back.
    pub fn start_over(&self, cents_per_minute: u32, ledger: &Ledger) -> Result<(), String> {
        let _alone = self.changing.lock().unwrap_or_else(PoisonError::into_inner);
        if self.read(ledger).is_ok() {
            return Ok(());
        }
        let known = ledger.of_a_day()?.into_iter().map(|entry| Start {
            lease: entry.lease,
            at_ms: entry.asked_ms,
            price: Price {
                cents_per_minute,
                minutes: entry.max_minutes,
            },
        });
        self.write(&known.collect::<Vec<_>>())
    }

    /// Count one that is about to be started.
    pub fn begin(
        &self,
        lease: &str,
        price: Price,
        most: u32,
        ledger: &Ledger,
    ) -> Result<(), String> {
        let _alone = self.changing.lock().unwrap_or_else(PoisonError::into_inner);
        let mut starts = self.read(ledger)?;
        Self::fits(&starts, price, most)?;
        starts.push(Start {
            lease: lease.to_string(),
            at_ms: now_ms(),
            price,
        });
        self.write(&starts)
    }

    /// It is over after so many minutes, 0 if it never ran.
    pub fn over(&self, lease: &str, minutes: u32, ledger: &Ledger) {
        let _alone = self.changing.lock().unwrap_or_else(PoisonError::into_inner);
        let changed = self.read(ledger).and_then(|mut starts| {
            let Some(start) = starts.iter_mut().find(|start| start.lease == lease) else {
                return Ok(());
            };
            start.price.minutes = start.price.minutes.min(minutes);
            self.write(&starts)
        });
        // Then it counts in full.
        if let Err(why) = changed {
            tracing::warn!(%why, "a simulator that is over");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(PathBuf);

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const ONE: Price = Price {
        cents_per_minute: 10,
        minutes: 30,
    };

    #[test]
    fn a_day_costs_no_more_than_it_may_whoever_starts_one() {
        let name = format!("devices-spent-{}", std::process::id());
        let folder = Folder(std::env::temp_dir().join(name));
        let file = folder.0.join("expo_spent.json");
        let ledger = Ledger::new(folder.0.join("expo.json"));
        let spent = Spent::new(file.clone());
        spent.begin("a", ONE, 600, &ledger).unwrap();
        spent.begin("b", ONE, 600, &ledger).unwrap();
        // A restart forgets nothing.
        let spent = Spent::new(file.clone());
        let full = spent.begin("c", ONE, 600, &ledger).unwrap_err();
        assert!(full.contains("$6.00") && full.contains("$3.00"), "{full}");
        assert!(spent.has_room(ONE, 900, &ledger).is_ok());
        // Twenty minutes are given back, too few for another one.
        spent.over("a", 10, &ledger);
        assert!(spent.has_room(ONE, 600, &ledger).is_err());
        spent.over("b", 0, &ledger);
        spent.begin("c", ONE, 600, &ledger).unwrap();
        // Over is over: nothing is counted up again.
        spent.over("a", 30, &ledger);
        assert_eq!(spent.read(&ledger).unwrap()[0].price.minutes, 10);

        let mut old = spent.read(&ledger).unwrap();
        for start in &mut old {
            start.at_ms -= DAY_MS;
        }
        spent.write(&old).unwrap();
        assert!(spent.has_room(ONE, 300, &ledger).is_ok(), "the next day");
    }

    #[test]
    fn a_count_that_is_gone_or_damaged_is_no_empty_one() {
        let name = format!("devices-spent-gone-{}", std::process::id());
        let folder = Folder(std::env::temp_dir().join(name));
        let file = folder.0.join("expo_spent.json");
        let ledger = Ledger::new(folder.0.join("expo.json"));
        let spent = Spent::new(file.clone());
        assert!(!spent.is_lost(&ledger), "nothing was started yet");
        spent.begin("a", ONE, 600, &ledger).unwrap();
        let entry = serde_json::json!([{
            "lease": "a", "name": "a", "project": "p", "platform": "ios", "asked_ms": now_ms(),
            "max_minutes": 30, "over": true
        }]);
        std::fs::write(folder.0.join("expo.json"), entry.to_string()).unwrap();
        for damage in [None, Some("[{")] {
            match damage {
                None => std::fs::remove_file(&file).unwrap(),
                Some(text) => std::fs::write(&file, text).unwrap(),
            }
            let why = spent.begin("b", ONE, 600, &ledger).unwrap_err();
            assert!(why.contains("Devices page"), "{why}");
            assert!(!why.contains("json") && !why.contains("remove"), "{why}");
            // To be over doesn't bring it back, either.
            spent.over("a", 0, &ledger);
            assert!(spent.is_lost(&ledger));
            // A person can: what is known counts in full.
            spent.start_over(10, &ledger).unwrap();
            assert!(spent.has_room(ONE, 599, &ledger).is_err());
            assert!(spent.has_room(ONE, 600, &ledger).is_ok());
        }
        // One that can be read isn't put back.
        spent.begin("b", ONE, 600, &ledger).unwrap();
        spent.start_over(10, &ledger).unwrap();
        assert!(spent.has_room(ONE, 600, &ledger).is_err());
    }
}
