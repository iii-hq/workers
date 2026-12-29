//! What the worker knows of one bucket's files: how many there are, in which
//! folders, and the newest of them.
//!
//! Its memory has a bound whatever the bucket holds: the newest
//! [`PER_FOLDER`] files of each folder, [`PER_BUCKET`] in all, are kept with
//! what the list shows. Of every other file only a fingerprint of its key
//! stays, so that a file written over is not counted twice and one deleted
//! stops counting.

use crate::backend::is_reserved_key;
use chrono::{DateTime, Utc};
use std::collections::btree_map::Range;
use std::collections::hash_map::{Entry, RandomState};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::BuildHasher;
use std::ops::Bound;
use std::sync::Arc;

/// The newest files of one folder that are kept.
pub const PER_FOLDER: usize = 40;
/// The files of one bucket that are kept.
pub const PER_BUCKET: usize = 5_000;
/// The first-level folders [`Index::folders`] answers.
pub const FOLDERS: usize = 50;
/// The first-level folders whose names are kept: more than [`FOLDERS`], so
/// that deleting the newest files of some leaves names for the others.
const NAMES: usize = 4 * FOLDERS;

/// A file as the list shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct File {
    pub key: Arc<str>,
    pub etag: String,
    pub size: u64,
    pub last_modified: DateTime<Utc>,
    pub content_type: Option<String>,
}

impl File {
    fn rank(&self) -> Rank {
        Rank {
            at: self.last_modified,
            key: self.key.clone(),
        }
    }
}

/// A file's place in its bucket: newest first, the same instant by key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rank {
    pub at: DateTime<Utc>,
    pub key: Arc<str>,
}

impl Ord for Rank {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        other
            .at
            .cmp(&self.at)
            .then_with(|| self.key.cmp(&other.key))
    }
}

impl PartialOrd for Rank {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// A first-level folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folder {
    /// With its final `/`.
    pub prefix: Arc<str>,
    pub files: u64,
    pub latest_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy)]
struct Top {
    files: u32,
    latest: DateTime<Utc>,
}

/// The folder a file is in, with its final `/`; `""` at the bucket's root.
pub fn folder_of(key: &str) -> &str {
    key.rfind('/').map_or("", |end| &key[..=end])
}

/// The first-level folder a file is under; `None` at the bucket's root.
fn top_of(key: &str) -> Option<&str> {
    key.find('/').map(|end| &key[..=end])
}

/// Whether the list never shows `key`: a folder marker, or one of the
/// worker's own.
pub fn is_hidden(key: &str) -> bool {
    key.is_empty() || key.ends_with('/') || is_reserved_key(key)
}

#[derive(Debug)]
pub struct Index {
    hasher: RandomState,
    /// The most files that are counted.
    max_files: usize,
    /// Not every file was counted: the bucket holds more than `max_files`,
    /// or its reading was cut short.
    partial: bool,
    /// Deletes took most of the files kept of a folder that has more.
    thin: bool,
    /// The fingerprint of every key counted.
    seen: HashSet<u64>,
    /// How many of them each folder holds, by the folder's fingerprint.
    folders: HashMap<u64, u32>,
    /// The same for the first-level folders, with everything below them.
    tops: HashMap<u64, Top>,
    /// The names of the first-level folders with the newest files.
    names: HashMap<u64, Arc<str>>,
    /// The files kept, newest first.
    files: BTreeMap<Rank, File>,
    /// When each file kept was written, by key.
    kept: HashMap<Arc<str>, DateTime<Utc>>,
    /// The files kept of each folder, newest first.
    by_folder: HashMap<u64, Vec<Rank>>,
}

impl Index {
    pub fn new(max_files: usize, hasher: RandomState) -> Self {
        Self {
            hasher,
            max_files,
            partial: false,
            thin: false,
            seen: HashSet::new(),
            folders: HashMap::new(),
            tops: HashMap::new(),
            names: HashMap::new(),
            files: BTreeMap::new(),
            kept: HashMap::new(),
            by_folder: HashMap::new(),
        }
    }

    /// How many files were counted.
    pub fn len(&self) -> usize {
        self.seen.len()
    }

    pub fn is_empty(&self) -> bool {
        self.seen.is_empty()
    }

    /// Whether every file of the bucket was counted.
    pub fn all(&self) -> bool {
        !self.partial
    }

    /// The bucket holds files that were not counted.
    pub fn set_partial(&mut self) {
        self.partial = true;
    }

    /// Whether only reading the bucket again can tell the newest files:
    /// deletes left a folder with fewer than half of what is kept of it, and
    /// it has more.
    pub fn is_thin(&self) -> bool {
        self.thin
    }

    /// When the newest file was written.
    pub fn latest_at(&self) -> Option<DateTime<Utc>> {
        self.files.first_key_value().map(|(rank, _)| rank.at)
    }

    /// The files kept, newest first, from `at` on (the files of that very
    /// instant included).
    pub fn range(&self, at: Option<DateTime<Utc>>) -> Range<'_, Rank, File> {
        let start = at.map_or(Bound::Unbounded, |at| {
            Bound::Included(Rank { at, key: "".into() })
        });
        self.files.range((start, Bound::Unbounded))
    }

    /// The file kept under `key`.
    pub fn get(&self, key: &str) -> Option<&File> {
        let (key, at) = self.kept.get_key_value(key)?;
        self.files.get(&Rank {
            at: *at,
            key: key.clone(),
        })
    }

    /// How many files of `file`'s folder are not kept, when `file` is the
    /// oldest one that is: they come after it. 0 for any other file.
    pub fn behind(&self, file: &File) -> u64 {
        let folder = self.hash(folder_of(&file.key));
        let Some(kept) = self.by_folder.get(&folder) else {
            return 0;
        };
        if kept.last().map(|rank| &rank.key) != Some(&file.key) {
            return 0;
        }
        let files = self.folders.get(&folder).copied().unwrap_or(0) as usize;
        files.saturating_sub(kept.len()) as u64
    }

    /// Add `file`, or put it in the place of the one its key held. Answers
    /// whether that changed anything.
    pub fn put(&mut self, mut file: File) -> bool {
        if is_hidden(&file.key) {
            return false;
        }
        let known = self.get(&file.key).cloned();
        if let Some(known) = &known {
            // A listing that has no content types does not take away the one
            // the write told.
            if file.content_type.is_none() && file.etag == known.etag {
                file.content_type.clone_from(&known.content_type);
            }
            if *known == file {
                return false;
            }
        }
        if self.count(&file.key) {
            let top = top_of(&file.key).map(|name| (self.hash(name), name));
            if let Some((hash, name)) = top
                && let Some(top) = self.tops.get_mut(&hash)
            {
                top.latest = top.latest.max(file.last_modified);
                if let Entry::Vacant(unnamed) = self.names.entry(hash) {
                    unnamed.insert(name.into());
                    self.forget_names();
                }
            }
        }
        if let Some(known) = &known {
            self.drop_kept(known);
        }
        let key = file.key.clone();
        self.keep(file);
        if let Some(known) = known {
            self.newest_went(&key, known.last_modified);
        }
        true
    }

    /// Take `key` out. Answers whether it was there.
    pub fn remove(&mut self, key: &str) -> bool {
        let kept = self.get(key).cloned();
        if let Some(file) = &kept {
            self.drop_kept(file);
        }
        let hash = self.hash(key);
        if !self.seen.remove(&hash) {
            return kept.is_some();
        }
        let folder = self.hash(folder_of(key));
        if let Some(files) = self.folders.get_mut(&folder) {
            *files = files.saturating_sub(1);
            let left = self.by_folder.get(&folder).map_or(0, Vec::len);
            self.thin |= left < PER_FOLDER / 2 && *files as usize > left;
            if *files == 0 {
                self.folders.remove(&folder);
            }
        }
        let Some(name) = top_of(key) else {
            return true;
        };
        let hash = self.hash(name);
        let Some(top) = self.tops.get_mut(&hash) else {
            return true;
        };
        top.files = top.files.saturating_sub(1);
        if top.files == 0 {
            self.tops.remove(&hash);
            self.names.remove(&hash);
            return true;
        }
        if let Some(file) = kept {
            self.newest_went(key, file.last_modified);
        }
        true
    }

    /// The file `key` of `at` went. When it was the newest of its first-level
    /// folder, the next one is, if it is among the files kept.
    fn newest_went(&mut self, key: &str, at: DateTime<Utc>) {
        let Some(name) = top_of(key) else {
            return;
        };
        let hash = self.hash(name);
        if self.tops.get(&hash).is_none_or(|top| at < top.latest) {
            return;
        }
        let next = self.files.keys().find(|rank| rank.key.starts_with(name));
        if let (Some(next), Some(top)) = (next, self.tops.get_mut(&hash)) {
            top.latest = next.at;
        }
    }

    /// The first-level folders, the one with the newest file first, at most
    /// [`FOLDERS`].
    pub fn folders(&self) -> Vec<Folder> {
        let mut folders: Vec<Folder> = self
            .names
            .iter()
            .filter_map(|(hash, name)| {
                let top = self.tops.get(hash)?;
                Some(Folder {
                    prefix: name.clone(),
                    files: u64::from(top.files),
                    latest_at: top.latest,
                })
            })
            .collect();
        folders.sort_by(|a, b| {
            b.latest_at
                .cmp(&a.latest_at)
                .then_with(|| a.prefix.cmp(&b.prefix))
        });
        folders.truncate(FOLDERS);
        folders
    }

    /// Take the content types `other` knows for the same versions of the
    /// files kept here.
    pub fn take_content_types(&mut self, other: &Index) {
        for file in self.files.values_mut() {
            if file.content_type.is_none()
                && let Some(known) = other.get(&file.key)
                && known.etag == file.etag
            {
                file.content_type.clone_from(&known.content_type);
            }
        }
    }

    fn hash(&self, text: &str) -> u64 {
        self.hasher.hash_one(text)
    }

    /// Count `key`. `false` when it is not one of the files counted: there
    /// are `max_files` already.
    fn count(&mut self, key: &str) -> bool {
        let hash = self.hash(key);
        if self.seen.contains(&hash) {
            return true;
        }
        if self.seen.len() >= self.max_files {
            self.partial = true;
            return false;
        }
        self.seen.insert(hash);
        let folder = self.hash(folder_of(key));
        *self.folders.entry(folder).or_default() += 1;
        if let Some(name) = top_of(key) {
            let hash = self.hash(name);
            self.tops
                .entry(hash)
                .or_insert(Top {
                    files: 0,
                    latest: DateTime::<Utc>::MIN_UTC,
                })
                .files += 1;
        }
        true
    }

    fn keep(&mut self, file: File) {
        let rank = file.rank();
        if self.files.len() >= PER_BUCKET
            && self
                .files
                .last_key_value()
                .is_some_and(|(last, _)| *last < rank)
        {
            return;
        }
        let folder = self.hash(folder_of(&file.key));
        let kept = self.by_folder.entry(folder).or_default();
        let place = kept.partition_point(|other| *other < rank);
        if place >= PER_FOLDER {
            return;
        }
        kept.insert(place, rank.clone());
        let over = (kept.len() > PER_FOLDER).then(|| kept.pop()).flatten();
        self.kept.insert(rank.key.clone(), rank.at);
        self.files.insert(rank, file);
        if let Some(over) = over {
            self.files.remove(&over);
            self.kept.remove(&over.key);
        }
        if self.files.len() > PER_BUCKET
            && let Some((_, last)) = self.files.last_key_value()
        {
            let last = last.clone();
            self.drop_kept(&last);
        }
    }

    fn drop_kept(&mut self, file: &File) {
        let rank = file.rank();
        self.files.remove(&rank);
        self.kept.remove(&rank.key);
        let folder = self.hash(folder_of(&file.key));
        if let Some(kept) = self.by_folder.get_mut(&folder) {
            kept.retain(|other| *other != rank);
            if kept.is_empty() {
                self.by_folder.remove(&folder);
            }
        }
    }

    /// Keep the names of the [`NAMES`] first-level folders with the newest
    /// files. A folder whose name went and that gets a newer file later is
    /// named again by that file.
    fn forget_names(&mut self) {
        if self.names.len() < 2 * NAMES {
            return;
        }
        let mut latest: Vec<(DateTime<Utc>, u64)> = self
            .names
            .keys()
            .map(|hash| {
                let at = self.tops.get(hash).map(|top| top.latest);
                (at.unwrap_or(DateTime::<Utc>::MIN_UTC), *hash)
            })
            .collect();
        latest.sort_unstable_by(|a, b| b.cmp(a));
        for (_, hash) in latest.drain(NAMES..) {
            self.names.remove(&hash);
        }
    }

    /// How many entries of every kind are held, for the tests of the bound.
    #[cfg(test)]
    fn held(&self) -> (usize, usize, usize) {
        (self.files.len(), self.names.len(), self.seen.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::seq::SliceRandom;
    use rand::{Rng, SeedableRng};

    pub fn at(second: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(1_800_000_000 + second, 0).unwrap()
    }

    fn file(key: &str, second: i64) -> File {
        File {
            key: key.into(),
            etag: format!("\"{key}@{second}\""),
            size: 1,
            last_modified: at(second),
            content_type: None,
        }
    }

    fn index(max_files: usize) -> Index {
        Index::new(max_files, RandomState::new())
    }

    fn keys(index: &Index) -> Vec<&str> {
        index.range(None).map(|(_, file)| &*file.key).collect()
    }

    #[test]
    fn newest_first_and_the_same_instant_by_key() {
        let mut index = index(100);
        for (key, second) in [("b", 5), ("a", 5), ("c", 9), ("d/x", 5), ("e", 1)] {
            assert!(index.put(file(key, second)));
        }
        assert_eq!(keys(&index), ["c", "a", "b", "d/x", "e"]);
        assert_eq!(index.latest_at(), Some(at(9)));
        let from: Vec<_> = index.range(Some(at(5))).map(|(_, f)| &*f.key).collect();
        assert_eq!(from, ["a", "b", "d/x", "e"]);
    }

    #[test]
    fn a_file_written_over_counts_once_and_a_deleted_one_not_at_all() {
        let mut index = index(100);
        assert!(index.put(file("a/1.png", 1)));
        assert!(
            !index.put(file("a/1.png", 1)),
            "the same again is no change"
        );
        assert!(index.put(file("a/1.png", 7)));
        assert!(index.put(file("a/2.png", 3)));
        assert_eq!(index.len(), 2);
        assert_eq!(keys(&index), ["a/1.png", "a/2.png"]);
        assert_eq!(index.folders()[0].files, 2);
        assert!(index.remove("a/1.png"));
        assert!(!index.remove("a/1.png"));
        assert!(!index.remove("never"));
        assert_eq!((index.len(), index.folders()[0].files), (1, 1));
        assert_eq!(index.folders()[0].latest_at, at(3));
        assert!(index.remove("a/2.png"));
        assert!(index.is_empty() && index.folders().is_empty());
        assert_eq!(index.latest_at(), None);
    }

    /// Also for the files of which only the count is kept.
    #[test]
    fn counts_stay_right_for_files_that_are_not_kept() {
        let mut index = index(10_000);
        for n in 0..100 {
            index.put(file(&format!("logs/{n:03}.log"), n));
        }
        assert_eq!((index.len(), index.held().0), (100, PER_FOLDER));
        // 000.log is long gone from the files kept: written over, then
        // deleted.
        index.put(file("logs/000.log", 500));
        assert_eq!((index.len(), keys(&index)[0]), (100, "logs/000.log"));
        assert!(index.remove("logs/001.log"));
        assert_eq!((index.len(), index.folders()[0].files), (99, 99));
        let oldest = index.range(None).last().unwrap().1.clone();
        assert_eq!(index.behind(&oldest), 59);
        let newest = index.range(None).next().unwrap().1.clone();
        assert_eq!(index.behind(&newest), 0);
    }

    #[test]
    fn folder_markers_and_the_worker_s_own_keys_are_never_there() {
        let mut index = index(100);
        for key in ["a/", ".iii-storage/probe/1", ""] {
            assert!(!index.put(file(key, 1)));
        }
        assert!(index.is_empty());
    }

    #[test]
    fn past_the_most_files_the_newest_still_enter() {
        let mut index = index(10);
        for n in 0..12 {
            index.put(file(&format!("{n}"), n));
        }
        assert_eq!(index.len(), 10);
        assert!(!index.all());
        assert_eq!(keys(&index)[0], "11");
        // One that was never counted takes nothing from the count.
        assert!(index.remove("11"));
        assert_eq!(index.len(), 10);
    }

    #[test]
    fn a_folder_that_lost_its_newest_files_asks_for_a_reading() {
        let mut index = index(1_000);
        for n in 0..60 {
            index.put(file(&format!("a/{n:02}"), n));
        }
        for n in (40..60).rev() {
            index.remove(&format!("a/{n:02}"));
        }
        assert!(!index.is_thin());
        index.remove("a/39");
        assert!(index.is_thin());
    }

    #[test]
    fn a_small_folder_is_never_thin() {
        let mut index = index(1_000);
        for n in 0..10 {
            index.put(file(&format!("a/{n}"), n));
        }
        for n in 0..10 {
            index.remove(&format!("a/{n}"));
            assert!(!index.is_thin());
        }
    }

    fn shuffled(files: usize, name: impl Fn(usize) -> String) -> Vec<File> {
        let mut all: Vec<File> = (0..files).map(|n| file(&name(n), n as i64)).collect();
        all.shuffle(&mut rand::rngs::StdRng::seed_from_u64(7));
        all
    }

    #[test]
    fn fifty_thousand_files_in_one_folder_keep_forty() {
        let mut index = index(50_000);
        for file in shuffled(50_000, |n| format!("nightly/{n:05}.log")) {
            index.put(file);
        }
        assert_eq!(index.held(), (PER_FOLDER, 1, 50_000));
        assert!(index.all());
        let newest: Vec<String> = (0..PER_FOLDER)
            .map(|n| format!("nightly/{:05}.log", 49_999 - n))
            .collect();
        assert_eq!(keys(&index), newest);
        assert_eq!(index.folders()[0].files, 50_000);
    }

    #[test]
    fn fifty_thousand_folders_keep_five_thousand_files_and_the_newest_names() {
        let mut index = index(50_000);
        for file in shuffled(50_000, |n| format!("job-{n:05}/out.json")) {
            index.put(file);
        }
        let (files, names, seen) = index.held();
        assert_eq!((files, seen), (PER_BUCKET, 50_000));
        assert!(names < 2 * NAMES, "{names} names");
        let folders = index.folders();
        assert_eq!(folders.len(), FOLDERS);
        for (n, folder) in folders.iter().enumerate() {
            assert_eq!(*folder.prefix, *format!("job-{:05}/", 49_999 - n));
            assert_eq!(folder.files, 1);
        }
        assert_eq!(keys(&index).last(), Some(&"job-45000/out.json"));
    }

    /// Any order of writes and deletes, against a plain map.
    #[test]
    fn it_agrees_with_a_plain_map() {
        for seed in 0..40 {
            let mut random = rand::rngs::StdRng::seed_from_u64(seed);
            let mut index = index(100_000);
            let mut plain: BTreeMap<String, i64> = BTreeMap::new();
            for _ in 0..1_500 {
                let folder = ["", "a/", "a/b/", "c/", "d/e/f/"][random.gen_range(0..5)];
                let key = format!("{folder}{}", random.gen_range(0..30));
                if random.gen_bool(0.3) {
                    assert_eq!(index.remove(&key), plain.remove(&key).is_some());
                } else {
                    let second = random.gen_range(0..1_000);
                    index.put(file(&key, second));
                    plain.insert(key, second);
                }
            }
            // At most 30 files a folder: all of them are kept.
            let mut expected: Vec<(&String, &i64)> = plain.iter().collect();
            expected.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
            let expected: Vec<&str> = expected.iter().map(|(key, _)| key.as_str()).collect();
            assert_eq!(keys(&index), expected, "seed {seed}");
            assert_eq!(index.len(), plain.len());
            for folder in index.folders() {
                let under = plain
                    .iter()
                    .filter(|(key, _)| key.starts_with(&*folder.prefix));
                let (files, latest) = under.fold((0, i64::MIN), |(files, latest), (_, second)| {
                    (files + 1, latest.max(*second))
                });
                assert_eq!((folder.files, folder.latest_at), (files, at(latest)));
            }
        }
    }
}
