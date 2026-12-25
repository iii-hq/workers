//! What is kept, and for how long. What a round said is kept always; how it
//! looked, for as long as the settings say.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Mutex;

use super::model::{Round, Scene};
use super::{Canvas, Store, lock, objects};
use crate::error::Res;
use crate::page::version::{Files, Version};
use crate::page::whole::{Whole, whole};

/// The rounds that keep how they looked, however old.
const ALWAYS: usize = 20;
const DAY: i64 = 24 * 60 * 60 * 1_000;
const NANOSECONDS: i64 = 1_000_000;
/// Whoever asked for an export has fetched it by then.
const FETCHED: i64 = 60 * 60 * 1_000;
/// A file is half written for a moment. One that is for this long was left by
/// a crash.
pub const HALF_WRITTEN: i64 = 60 * 1_000;

/// A version is a short list of names; this is more than the longest.
const A_VERSION: u64 = 256 * 1024;
/// Bytes of history a person is told of.
const MUCH: u64 = 500_000_000;
const MEASURED_FOR: i64 = 10 * 60 * 1_000;

/// What the history of each canvas takes, and when it was measured.
#[derive(Default)]
pub struct Sizes(Mutex<HashMap<String, (i64, u64)>>);

/// The objects of a canvas, whatever is in its folders now.
struct Kept<'a>(&'a super::dir::Dir);

impl Files for Kept<'_> {
    fn sha(&mut self, _: &super::names::Rel) -> Res<Option<String>> {
        Ok(None)
    }
    fn bytes(&mut self, sha: &str) -> Res<Option<Vec<u8>>> {
        objects::get(self.0, sha)
    }
}

impl Canvas<'_> {
    /// A version's page, written whole.
    pub fn whole(&self, version: &Version) -> Res<Whole> {
        whole(version, &mut Kept(&self.dir))
    }

    /// Whether what a version draws with is still here.
    pub fn is_kept(&self, version: &str) -> bool {
        objects::has(&self.dir, version).unwrap_or(false)
    }

    /// Whether nobody can see any more how one of these screens looked.
    pub fn is_lost(&self, scene: &Scene) -> bool {
        let mut versions = scene.boards.iter().filter_map(|b| b.version.as_deref());
        versions.any(|version| !self.is_kept(version))
    }

    /// The rounds among these that ended with a screen that isn't here.
    pub(crate) fn without_look(&self, rounds: impl IntoIterator<Item = u32>) -> Res<BTreeSet<u32>> {
        let mut without = BTreeSet::new();
        for n in rounds {
            let after = self.read_round(n)?.after;
            if after.is_some_and(|after| self.is_lost(&after)) {
                without.insert(n);
            }
        }
        Ok(without)
    }

    /// From when on everything is kept, in milliseconds: the last day, and
    /// before it as much as the rounds that went on in it. Between how a round
    /// began and how it ended there is what its agent may still go back to.
    fn lately(&mut self, numbers: &[u32]) -> Res<i64> {
        let day = self.now - DAY;
        let mut since = day;
        for n in numbers {
            let round = self.round(*n)?;
            let going_on = round.done_at.is_none_or(|done| done >= day);
            if let Some(began) = round.started_at.filter(|_| going_on) {
                since = since.min(began);
            }
        }
        Ok(since)
    }

    /// Deletes the bytes no kept round needs. How many files went.
    pub fn sweep(&mut self, days: u32) -> Res<usize> {
        let numbers = self.round_numbers()?;
        // Of files, whose times are the machine's.
        let lately = self.lately(&numbers)? - super::clock::ahead();
        let lately = lately.saturating_mul(NANOSECONDS);
        let last = numbers.len().saturating_sub(ALWAYS);
        let since = self.now - i64::from(days) * DAY;
        let mut versions: HashSet<String> = self
            .file
            .boards
            .iter()
            .filter_map(|board| board.version.clone())
            .collect();
        for (at, n) in numbers.into_iter().enumerate() {
            // One that can't be read may need anything: nothing is deleted.
            let round = self.round(n)?;
            let when = |round: &Round| round.done_at.unwrap_or(i64::MAX);
            if at >= last || when(round) >= since {
                let scenes = round.before.iter().chain(&round.after);
                let shown = scenes.flat_map(|scene| &scene.boards);
                versions.extend(shown.filter_map(|board| board.version.clone()));
            }
        }
        let mut kept: HashSet<String> = self
            .file
            .boards
            .iter()
            .filter_map(|board| board.seen.as_ref().map(|seen| seen.sha.clone()))
            .chain(self.file.files.values().map(|seen| seen.sha.clone()))
            .collect();
        let objects = objects::all(&self.dir)?;
        for (sha, stat) in &objects {
            if stat.time >= lately {
                kept.insert(sha.clone());
                // A version, unless it is a page or a picture.
                if stat.size < A_VERSION {
                    versions.insert(sha.clone());
                }
            }
        }
        for id in &versions {
            if let Ok(version) = self.version(id) {
                kept.extend(version.shas().map(str::to_string));
            }
        }
        for (name, stat) in self.dir.files("shots")? {
            // `<version>-<width>.png`.
            let of = name.split(['-', '.']).next().unwrap_or_default();
            if !versions.contains(of) && stat.time < lately {
                self.dir.remove(&super::rel(&format!("shots/{name}")))?;
            }
        }
        kept.extend(versions);
        let before = files_before(FETCHED);
        for (name, stat) in self.dir.files("exports")? {
            if stat.time < before {
                self.dir.remove(&super::rel(&format!("exports/{name}")))?;
            }
        }
        self.sweep_halves()?;
        let mut swept = 0;
        for (sha, _) in objects.iter().filter(|(sha, _)| !kept.contains(sha)) {
            swept += usize::from(objects::remove(&self.dir, sha)?);
        }
        Ok(swept)
    }

    /// Deletes what a crash left half written. How many files went.
    fn sweep_halves(&self) -> Res<usize> {
        let before = files_before(HALF_WRITTEN);
        let mut swept = 0;
        let mut add = |folder: &str, went: Res<usize>| match went {
            Ok(count) => swept += count,
            Err(refusal) => self.stays(folder, &refusal),
        };
        for folder in ["", "boards", "assets"] {
            add(folder, self.rescue(folder, before));
        }
        // Nobody but this worker writes in these.
        let shelves = self.dir.folders("objects")?.into_iter();
        let shelves = shelves.map(|shelf| format!("objects/{shelf}"));
        for folder in ["rounds", "shots", "exports"]
            .map(String::from)
            .into_iter()
            .chain(shelves)
        {
            let went = self.dir.halves(&folder, before).map(|halves| {
                let went = |half: &String| self.dir.remove_half(&folder, half);
                halves.iter().filter(|half| went(half) == Ok(true)).count()
            });
            add(&folder, went);
        }
        Ok(swept)
    }

    /// What all its versions and their pictures take on disk, once that is
    /// much. It is measured now and then.
    pub fn heavy_history(&self) -> Res<Option<u64>> {
        let known = lock(&self.sizes.0).get(&self.id).copied();
        let size = match known {
            Some((at, size)) if (at..at + MEASURED_FOR).contains(&self.now) => size,
            _ => {
                let shots = self.dir.files("shots")?.into_iter();
                let all = objects::all(&self.dir)?.into_iter().chain(shots);
                let size = all.map(|(_, stat)| stat.size).sum();
                lock(&self.sizes.0).insert(self.id.clone(), (self.now, size));
                size
            }
        };
        Ok((size > MUCH).then_some(size))
    }
}

/// The time of a file that is `age` milliseconds old now.
fn files_before(age: i64) -> i64 {
    (super::now() - super::clock::ahead() - age).saturating_mul(NANOSECONDS)
}

impl Store {
    /// Deletes what a crash of this worker left half written on every canvas.
    pub fn sweep_halves(&self) -> Res<usize> {
        let mut swept = 0;
        for id in self.ids()? {
            let gate = self.gate(&id)?;
            let _alone = lock(&gate);
            match self.open(&id).and_then(|canvas| canvas.sweep_halves()) {
                Ok(count) => swept += count,
                Err(refusal) => tracing::warn!(canvas = %id, "{refusal}"),
            }
        }
        Ok(swept)
    }

    /// Goes through every canvas once a day.
    pub fn sweep(&self, days: u32) -> Res<usize> {
        let mut swept = 0;
        for id in self.ids()? {
            match self.with(&id, |canvas| canvas.sweep(days)) {
                Ok(count) => swept += count,
                Err(refusal) => tracing::warn!(canvas = %id, "{refusal}"),
            }
        }
        Ok(swept)
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::*;
    use super::*;
    use crate::error::codes;

    #[test]
    fn what_old_rounds_looked_like_goes_and_what_they_said_stays() {
        let box_ = canvas();
        for n in 0..30 {
            box_.draw("cart", &format!("<p>{n}"));
            box_.finish();
        }
        assert_eq!(box_.store.sweep(90).unwrap(), 0, "all of it is recent");
        box_.store.pass(91 * DAY);
        // The page and the version of each, but the one round 11 began with.
        assert_eq!(box_.store.sweep(90).unwrap(), 2 * 9);
        let back = |n| box_.with(|canvas| canvas.bring_back(n, None, None));
        assert_eq!(back(5).unwrap_err().code, codes::DROPPED);
        assert_eq!(box_.round(5).changed.len(), 1);
        assert_eq!(back(10).unwrap().n, 31);
        assert_eq!(box_.with(|canvas| canvas.page("cart")).unwrap(), "<p>9");
        assert_eq!(
            box_.store.sweep(90).unwrap(),
            0,
            "what is drawn now is kept"
        );
    }

    /// One the agent drew and drew again before the round ended.
    #[test]
    fn what_lies_between_goes_a_day_after_the_round() {
        let box_ = canvas();
        box_.with(|canvas| canvas.start_round("A cart", None, None))
            .unwrap();
        box_.file("assets/a.png", crate::page::kind::tests::png(4, 4));
        let between = box_.draw("cart", "<img src=assets/a.png>").version.unwrap();
        box_.file(&format!("shots/{between}-320.png"), "a");
        box_.draw("cart", "<p>2");
        std::fs::remove_file(box_.path("assets/a.png")).unwrap();
        // A round may take days.
        box_.store.pass(3 * DAY);
        assert_eq!(box_.store.sweep(90).unwrap(), 0, "it is being drawn");
        box_.finish();
        box_.store.pass(DAY / 2);
        assert_eq!(box_.store.sweep(90).unwrap(), 0, "it just ended");
        box_.store.pass(DAY);
        // The page, its picture and the version of both.
        assert_eq!(box_.store.sweep(90).unwrap(), 3);
        assert!(!box_.path(&format!("shots/{between}-320.png")).exists());
        assert_eq!(box_.with(|canvas| canvas.page("cart")).unwrap(), "<p>2");
    }

    #[test]
    fn much_history_is_told_and_measured_now_and_then() {
        let box_ = canvas();
        let told = || box_.with(|canvas| canvas.heavy_history()).unwrap();
        box_.draw("cart", "<p>1");
        assert_eq!(told(), None);
        // As long as it says, and nothing on the disk.
        let big = format!("objects/ab/{}", "c".repeat(62));
        box_.file(&big, "");
        let big = std::fs::File::create(box_.path(&big)).unwrap();
        big.set_len(MUCH).unwrap();
        assert_eq!(told(), None, "it was measured a moment ago");
        box_.store.pass(MEASURED_FOR);
        assert!(told().unwrap() > MUCH);
    }

    #[test]
    fn pictures_and_leftovers_of_nothing_go() {
        let box_ = canvas();
        let version = box_.draw("cart", "<p>1").version.unwrap();
        box_.file(&format!("shots/{version}-320.png"), "a");
        box_.file("shots/0000-320.png", "b");
        box_.file("rounds/001.json", "{");
        box_.store.pass(2 * DAY);
        assert_eq!(box_.store.sweep(0).unwrap(), 0, "a round can't be read");
        std::fs::remove_file(box_.path("rounds/001.json")).unwrap();
        box_.store.sweep(0).unwrap();
        assert!(box_.path(&format!("shots/{version}-320.png")).exists());
        assert!(!box_.path("shots/0000-320.png").exists());
        assert_eq!(box_.with(|canvas| canvas.page("cart")).unwrap(), "<p>1");
    }

    #[test]
    fn what_a_crash_left_half_written_goes_and_what_is_being_written_stays() {
        let box_ = canvas();
        box_.draw("cart", "<p>1");
        let shelf = std::fs::read_dir(box_.path("objects")).unwrap().next();
        let shelf = shelf.unwrap().unwrap().file_name().into_string().unwrap();
        let shelf = format!("objects/{shelf}/.half-a");
        let left = ["boards/.half-a", ".half-a", "rounds/.half-a", &shelf];
        for (at, name) in left.iter().enumerate() {
            box_.file(name, "half a");
            let file = std::fs::File::options()
                .write(true)
                .open(box_.path(name))
                .unwrap();
            let age = std::time::Duration::from_secs(70 + at as u64);
            file.set_modified(std::time::SystemTime::now() - age)
                .unwrap();
        }
        box_.file("boards/.half-b", "being written");
        assert_eq!(box_.store.sweep_halves().unwrap(), left.len());
        assert!(left.iter().all(|name| !box_.path(name).exists()));
        assert!(box_.path("boards/.half-b").exists());
        assert!(box_.path("boards/cart.html").exists());
    }
}
