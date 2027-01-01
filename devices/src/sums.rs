//! What a person allowed a chat to spend: so many minutes of simulators that
//! cost money, at one source, for a day. Asked for on the card of
//! `devices::open-paid`, and used up by `devices::open`.

use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Serialize};

use crate::expo::ledger::now_ms;
use crate::file;

const DAY_MS: u64 = 24 * 60 * 60 * 1000;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Sum {
    /// The chat a person has on screen: its sub-agents have none of their own.
    chat: String,
    source: String,
    /// What the person agreed to besides: the price, and who pays.
    terms: String,
    minutes: u32,
    since_ms: u64,
    #[serde(default)]
    taken: Vec<Taken>,
}

/// Which sum: a chat's, at a source, as long as its terms are the same.
#[derive(Debug, Clone, Copy)]
pub struct Whose<'a> {
    pub chat: &'a str,
    pub source: &'a str,
    pub terms: &'a str,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Taken {
    lease: String,
    /// As long as it may run, until it is over: then as long as it ran.
    minutes: u32,
    over: bool,
}

impl Sum {
    fn left(&self) -> u32 {
        let taken = self.taken.iter().map(|t| t.minutes).sum();
        self.minutes.saturating_sub(taken)
    }

    fn age(&self) -> u64 {
        now_ms().saturating_sub(self.since_ms)
    }

    /// What still runs of it.
    fn runs(&self) -> impl Iterator<Item = &Taken> {
        self.taken.iter().filter(|t| !t.over)
    }
}

pub struct Sums {
    file: PathBuf,
    /// One change at a time.
    changing: Mutex<()>,
}

impl Sums {
    pub fn new(file: PathBuf) -> Self {
        Self {
            file,
            changing: Mutex::default(),
        }
    }

    /// Without its notes nothing is allowed any more, and the person is asked
    /// again.
    fn read(&self) -> Vec<Sum> {
        let sums: Option<Vec<Sum>> = file::read(&self.file).unwrap_or_else(|error| {
            tracing::warn!(%error, "what chats may spend can't be read any more");
            None
        });
        let mut sums = sums.unwrap_or_default();
        // One that ended is kept a while for what still runs of it: that counts
        // in the next one.
        sums.retain(|s| s.age() < DAY_MS || (s.age() < 2 * DAY_MS && s.runs().next().is_some()));
        sums
    }

    fn write(&self, sums: &[Sum]) -> Result<(), String> {
        file::write(&self.file, &sums).map_err(|_| "could not note what this chat may spend".into())
    }

    /// Minutes that count in the chat's next sum already, as they still run.
    pub fn in_use(&self, chat: &str, source: &str, runs: impl Fn(&str) -> bool) -> u32 {
        let sums = self.read();
        let sum = sums.iter().find(|s| s.chat == chat && s.source == source);
        let taken = sum.into_iter().flat_map(Sum::runs);
        taken.filter(|t| runs(&t.lease)).map(|t| t.minutes).sum()
    }

    /// The person said yes to so many minutes from now on. What still runs of an
    /// earlier sum counts.
    pub fn allow(&self, whose: Whose<'_>, minutes: u32) -> Result<(), String> {
        let _alone = self.changing.lock().unwrap_or_else(PoisonError::into_inner);
        let mut sums = self.read();
        let same = |sum: &Sum| sum.chat == whose.chat && sum.source == whose.source;
        let before = sums.iter().position(same).map(|at| sums.swap_remove(at));
        let mut taken = before.map(|sum| sum.taken).unwrap_or_default();
        taken.retain(|t| !t.over);
        sums.push(Sum {
            chat: whose.chat.to_string(),
            source: whose.source.to_string(),
            terms: whose.terms.to_string(),
            minutes,
            since_ms: now_ms(),
            taken,
        });
        self.write(&sums)
    }

    /// Start `lease`, which may run for `minutes`, if the chat has as many left:
    /// false when it hasn't. `runs` tells whether one can still be running: one
    /// that never came costs nothing.
    pub fn take(
        &self,
        whose: Whose<'_>,
        (lease, minutes): (&str, u32),
        runs: impl Fn(&str) -> bool,
        start: impl FnOnce() -> Result<(), String>,
    ) -> Result<bool, String> {
        let _alone = self.changing.lock().unwrap_or_else(PoisonError::into_inner);
        let mut sums = self.read();
        let same = |sum: &&mut Sum| {
            (sum.chat.as_str(), sum.source.as_str()) == (whose.chat, whose.source)
                && sum.terms == whose.terms
                && sum.age() < DAY_MS
        };
        let Some(sum) = sums.iter_mut().find(same) else {
            return Ok(false);
        };
        sum.taken.retain(|t| t.over || runs(&t.lease));
        if sum.left() < minutes {
            return Ok(false);
        }
        sum.taken.push(Taken {
            lease: lease.to_string(),
            minutes,
            over: false,
        });
        // What can't be noted isn't started.
        self.write(&sums)?;
        if let Err(why) = start() {
            for sum in &mut sums {
                sum.taken.retain(|t| t.lease != lease);
            }
            if let Err(why) = self.write(&sums) {
                tracing::warn!(%why, "a simulator that didn't start");
            }
            return Err(why);
        }
        Ok(true)
    }

    /// One is over, after so many minutes: the rest of what it could have run is
    /// the chat's again.
    pub fn over(&self, lease: &str, ran: u32) {
        let _alone = self.changing.lock().unwrap_or_else(PoisonError::into_inner);
        let mut sums = self.read();
        let taken = sums.iter_mut().flat_map(|sum| &mut sum.taken);
        let Some(taken) = taken.into_iter().find(|t| t.lease == lease && !t.over) else {
            return;
        };
        taken.minutes = taken.minutes.min(ran);
        taken.over = true;
        if let Err(why) = self.write(&sums) {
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

    fn folder(name: &str) -> Folder {
        let name = format!("devices-sums-{name}-{}", std::process::id());
        Folder(std::env::temp_dir().join(name))
    }

    fn sums(folder: &Folder) -> Sums {
        Sums::new(folder.0.join("_sums.json"))
    }

    fn whose(chat: &str) -> Whose<'_> {
        Whose {
            chat,
            source: "expo",
            terms: "10 p",
        }
    }

    fn take(sums: &Sums, chat: &str, lease: &str) -> bool {
        sums.take(whose(chat), (lease, 30), |_| true, || Ok(()))
            .unwrap()
    }

    #[test]
    fn a_chat_spends_what_it_was_allowed_and_no_more() {
        let folder = folder("spend");
        let kept = sums(&folder);
        assert!(!take(&kept, "1", "a"), "nobody allowed anything");
        kept.allow(whose("1"), 60).unwrap();
        assert!(!take(&kept, "2", "a"), "another chat");
        for other in [
            Whose {
                source: "other",
                ..whose("1")
            },
            // The price went up, or somebody else pays.
            Whose {
                terms: "20 p",
                ..whose("1")
            },
        ] {
            let taken = kept.take(other, ("a", 30), |_| true, || panic!("not there"));
            assert_eq!(taken, Ok(false));
        }
        assert!(take(&kept, "1", "a"));
        // A restart forgets nothing.
        let kept = sums(&folder);
        assert!(take(&kept, "1", "b"));
        assert!(!take(&kept, "1", "c"), "60 are gone");
        // One ran for ten minutes: 20 are left, less than another can take.
        kept.over("a", 10);
        assert!(!take(&kept, "1", "c"));
        kept.over("b", 20);
        assert!(take(&kept, "1", "c"));
        // The next yes counts what still runs.
        assert_eq!(kept.in_use("1", "expo", |_| true), 30);
        kept.allow(whose("1"), 59).unwrap();
        assert!(!take(&kept, "1", "d"));
        kept.allow(whose("1"), 60).unwrap();
        assert!(take(&kept, "1", "d"));
    }

    #[test]
    fn one_that_never_came_costs_nothing() {
        let folder = folder("never");
        let kept = sums(&folder);
        kept.allow(whose("1"), 30).unwrap();
        let failed = kept.take(whose("1"), ("a", 30), |_| true, || Err("no".into()));
        assert_eq!(failed, Err("no".into()));
        assert!(take(&kept, "1", "b"));
        assert!(!take(&kept, "1", "c"));
        assert_eq!(kept.in_use("1", "expo", |_| false), 0);
        assert!(
            kept.take(whose("1"), ("c", 30), |_| false, || Ok(()))
                .unwrap()
        );
    }

    #[test]
    fn a_day_later_or_without_its_notes_the_person_is_asked_again() {
        let folder = folder("day");
        let kept = sums(&folder);
        kept.allow(whose("1"), 90).unwrap();
        assert!(take(&kept, "1", "a"));
        let mut old = kept.read();
        old[0].since_ms -= DAY_MS;
        kept.write(&old).unwrap();
        assert!(!take(&kept, "1", "b"));
        // What runs on counts tomorrow, too.
        kept.allow(whose("1"), 59).unwrap();
        assert!(!take(&kept, "1", "b"));
        std::fs::write(folder.0.join("_sums.json"), "[{").unwrap();
        assert!(!take(&kept, "1", "b"));
    }
}
