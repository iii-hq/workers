//! One page of the newest files of several buckets.
//!
//! The order is total: newest first, the same instant by bucket, then by
//! key. A long run of one folder is folded into its first files and one that
//! stands for the others. A cursor says where the page ended and how far the
//! run it ended in had come, never how many files came before it, so a file
//! that arrives between two pages moves nothing.

use super::index::{File, Index, Rank, folder_of};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::collections::btree_map::Range;
use std::sync::Arc;

/// The pieces a run of pictures and videos may take.
pub const PICTURES_IN_A_RUN: u32 = 24;
/// The pieces a run of anything else may take.
pub const OTHERS_IN_A_RUN: u32 = 4;

/// What to answer.
#[derive(Debug, Clone, Default)]
pub struct Query {
    pub limit: usize,
    /// At most this many of each bucket.
    pub per_bucket: Option<u32>,
    /// Where the page before ended.
    pub before: Option<Cursor>,
}

/// One piece of the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub bucket: String,
    pub file: File,
    /// The files it stands for besides itself.
    pub rest: Option<Rest>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rest {
    pub prefix: String,
    pub files: u64,
}

/// Where a page ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cursor {
    /// When the last file was written: seconds, and nanoseconds of the next.
    s: i64,
    n: u32,
    #[serde(rename = "b")]
    bucket: String,
    #[serde(rename = "k")]
    key: String,
    /// The pieces of the run it ended in, and whether they are pictures.
    #[serde(rename = "r", default)]
    run: u32,
    #[serde(rename = "p", default)]
    pictures: bool,
    /// The pieces each bucket had, when the question had a `per_bucket`.
    #[serde(rename = "c", default, skip_serializing_if = "BTreeMap::is_empty")]
    counts: BTreeMap<String, u32>,
}

impl Cursor {
    pub fn encode(&self) -> String {
        URL_SAFE_NO_PAD.encode(serde_json::to_vec(self).unwrap_or_default())
    }

    /// `None` when `text` is not something [`Cursor::encode`] wrote.
    pub fn decode(text: &str) -> Option<Self> {
        let cursor: Self = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(text).ok()?).ok()?;
        let sound = cursor.run < most(cursor.pictures) && cursor.at().is_some();
        sound.then_some(cursor)
    }

    fn at(&self) -> Option<DateTime<Utc>> {
        DateTime::from_timestamp(self.s, self.n)
    }
}

/// Files that fold together: one folder of one bucket, pictures and videos
/// apart from the rest.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Kind {
    bucket: String,
    folder: String,
    pictures: bool,
}

impl Kind {
    fn of(bucket: &str, file: &File) -> Self {
        Self {
            bucket: bucket.to_string(),
            folder: folder_of(&file.key).to_string(),
            pictures: is_picture(file),
        }
    }

    fn holds(&self, bucket: &str, file: &File) -> bool {
        self.bucket == bucket
            && self.folder == folder_of(&file.key)
            && self.pictures == is_picture(file)
    }
}

/// The pieces a run may take.
fn most(pictures: bool) -> u32 {
    if pictures {
        PICTURES_IN_A_RUN
    } else {
        OTHERS_IN_A_RUN
    }
}

/// The files of one bucket that are still to come.
struct Source<'a> {
    bucket: &'a str,
    index: &'a Index,
    next: Option<&'a File>,
    files: Range<'a, Rank, File>,
    pieces: u32,
}

struct Walk<'a>(Vec<Source<'a>>);

impl<'a> Walk<'a> {
    fn new(sources: &[(&'a str, &'a Index)], query: &Query) -> Self {
        let after = query
            .before
            .as_ref()
            .and_then(|cursor| Some((cursor.at()?, cursor)));
        Self(
            sources
                .iter()
                .map(|(bucket, index)| {
                    let mut files = index.range(after.as_ref().map(|(at, _)| *at));
                    let mut next = files.next().map(|(_, file)| file);
                    if let Some((at, cursor)) = &after {
                        while let Some(file) = next
                            && file.last_modified == *at
                            && (*bucket, &*file.key) <= (&*cursor.bucket, &*cursor.key)
                        {
                            next = files.next().map(|(_, file)| file);
                        }
                    }
                    let pieces = after
                        .as_ref()
                        .and_then(|(_, cursor)| cursor.counts.get(*bucket).copied())
                        .unwrap_or(0);
                    let mut source = Source {
                        bucket,
                        index,
                        next,
                        files,
                        pieces,
                    };
                    source.stop_at(query.per_bucket);
                    source
                })
                .collect(),
        )
    }

    /// The source of the next file in the order.
    fn first(&self) -> Option<usize> {
        self.0
            .iter()
            .enumerate()
            .filter_map(|(at, source)| Some((at, source.bucket, source.next?)))
            .min_by(|(_, a_bucket, a), (_, b_bucket, b)| {
                b.last_modified
                    .cmp(&a.last_modified)
                    .then_with(|| a_bucket.cmp(b_bucket))
                    .then_with(|| a.key.cmp(&b.key))
            })
            .map(|(at, _, _)| at)
    }

    /// The next file in the order, when it belongs to `kind`.
    fn next_of(&mut self, kind: &Kind) -> Option<&'a File> {
        let at = self.first()?;
        let source = &mut self.0[at];
        kind.holds(source.bucket, source.next?)
            .then(|| source.take())
            .flatten()
    }
}

impl<'a> Source<'a> {
    fn take(&mut self) -> Option<&'a File> {
        let next = self.files.next().map(|(_, file)| file);
        std::mem::replace(&mut self.next, next)
    }

    /// Nothing more of this bucket once it has `most` pieces: from there on
    /// its files are not in the answer, nor part what is.
    fn stop_at(&mut self, most: Option<u32>) {
        if most.is_some_and(|most| self.pieces >= most) {
            self.next = None;
        }
    }
}

/// The page `query` asks for, and where the next one starts, if there is
/// one.
pub fn page(sources: &[(&str, &Index)], query: &Query) -> (Vec<Entry>, Option<Cursor>) {
    let mut walk = Walk::new(sources, query);
    let mut entries = Vec::new();
    // The run the page before ended in goes on here.
    let mut run: Option<(Kind, u32)> = query.before.as_ref().and_then(|cursor| {
        (cursor.run > 0).then(|| {
            let kind = Kind {
                bucket: cursor.bucket.clone(),
                folder: folder_of(&cursor.key).to_string(),
                pictures: cursor.pictures,
            };
            (kind, cursor.run)
        })
    });
    let mut last: Option<(String, Arc<str>, DateTime<Utc>)> = None;
    while entries.len() < query.limit {
        let Some(at) = walk.first() else {
            break;
        };
        let (bucket, index) = (walk.0[at].bucket, walk.0[at].index);
        let Some(file) = walk.0[at].take() else {
            break;
        };
        let (kind, pieces) = match run.take() {
            Some((kind, pieces)) if kind.holds(bucket, file) => (kind, pieces + 1),
            _ => (Kind::of(bucket, file), 1),
        };
        let mut end = file;
        let mut rest = index.behind(file);
        if pieces >= most(kind.pictures) {
            // The last piece a run gets: it stands for the others.
            while let Some(more) = walk.next_of(&kind) {
                rest += 1 + index.behind(more);
                end = more;
            }
        } else {
            run = Some((kind.clone(), pieces));
        }
        last = Some((bucket.to_string(), end.key.clone(), end.last_modified));
        entries.push(Entry {
            bucket: bucket.to_string(),
            file: file.clone(),
            rest: (rest > 0).then_some(Rest {
                prefix: kind.folder,
                files: rest,
            }),
        });
        walk.0[at].pieces = walk.0[at].pieces.saturating_add(1);
        walk.0[at].stop_at(query.per_bucket);
    }
    let more = walk.first().is_some();
    let next = last.filter(|_| more).map(|(bucket, key, at)| Cursor {
        s: at.timestamp(),
        n: at.timestamp_subsec_nanos(),
        bucket,
        key: key.to_string(),
        run: run.as_ref().map_or(0, |(_, pieces)| *pieces),
        pictures: run.is_some_and(|(kind, _)| kind.pictures),
        counts: if query.per_bucket.is_some() {
            walk.0
                .iter()
                .filter(|source| source.pieces > 0)
                .map(|source| (source.bucket.to_string(), source.pieces))
                .collect()
        } else {
            BTreeMap::new()
        },
    });
    (entries, next)
}

/// Whether a file is a picture or a video: by its content type when the list
/// has a telling one, else by its ending.
fn is_picture(file: &File) -> bool {
    if let Some(kind) = file.content_type.as_deref() {
        let kind = kind.trim().to_ascii_lowercase();
        if kind.starts_with("image/") || kind.starts_with("video/") {
            return true;
        }
        if !matches!(
            &*kind,
            "" | "application/octet-stream" | "binary/octet-stream"
        ) {
            return false;
        }
    }
    let name = file.key.rsplit('/').next().unwrap_or("");
    let Some((_, ending)) = name.rsplit_once('.') else {
        return false;
    };
    matches!(
        &*ending.to_ascii_lowercase(),
        "png"
            | "jpg"
            | "jpeg"
            | "jfif"
            | "gif"
            | "webp"
            | "avif"
            | "heic"
            | "heif"
            | "bmp"
            | "tif"
            | "tiff"
            | "ico"
            | "svg"
            | "mp4"
            | "m4v"
            | "mov"
            | "webm"
            | "mkv"
            | "avi"
            | "3gp"
            | "ogv"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::{Rng, SeedableRng};
    use std::collections::hash_map::RandomState;

    fn at(second: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(1_800_000_000 + second, 0).unwrap()
    }

    fn put(index: &mut Index, key: &str, second: i64) {
        index.put(File {
            key: key.into(),
            etag: String::new(),
            size: 1,
            last_modified: at(second),
            content_type: None,
        });
    }

    fn index(files: &[(&str, i64)]) -> Index {
        let mut index = Index::new(100_000, RandomState::new());
        for (key, second) in files {
            put(&mut index, key, *second);
        }
        index
    }

    fn all(limit: usize) -> Query {
        Query {
            limit,
            ..Query::default()
        }
    }

    /// `bucket/key`, and `+n` when it stands for n more.
    fn words(entries: &[Entry]) -> Vec<String> {
        entries
            .iter()
            .map(|entry| {
                let rest = entry.rest.as_ref().map_or(String::new(), |rest| {
                    format!(" +{} {}", rest.files, rest.prefix)
                });
                format!("{}:{}{rest}", entry.bucket, entry.file.key)
            })
            .collect()
    }

    /// `files` in one folder, the newest numbered 0.
    fn run(folder: &str, ending: &str, files: usize) -> Index {
        let mut index = Index::new(100_000, RandomState::new());
        for n in 0..files {
            put(&mut index, &format!("{folder}{n:03}.{ending}"), -(n as i64));
        }
        index
    }

    /// Every page of `limit`, one after the other.
    fn through(sources: &[(&str, &Index)], limit: usize, per_bucket: Option<u32>) -> Vec<Entry> {
        let mut entries = Vec::new();
        let mut before = None;
        loop {
            let query = Query {
                limit,
                per_bucket,
                before,
            };
            let (page, next) = page(sources, &query);
            assert!(page.len() <= limit);
            entries.extend(page);
            let Some(next) = next else {
                return entries;
            };
            assert_eq!(Cursor::decode(&next.encode()).as_ref(), Some(&next));
            before = Some(next);
        }
    }

    #[test]
    fn newest_first_then_by_bucket_then_by_key() {
        let (b, a) = (
            index(&[("z", 5), ("y", 5), ("new", 9)]),
            index(&[("z", 5), ("old", 1)]),
        );
        let sources = [("b", &b), ("a", &a)];
        let (entries, next) = page(&sources, &all(10));
        assert_eq!(words(&entries), ["b:new", "a:z", "b:y", "b:z", "a:old"]);
        assert_eq!(next, None);
    }

    #[test]
    fn a_run_as_long_as_allowed_stays_whole() {
        for (ending, most) in [("png", 24), ("mp4", 24), ("log", 4), ("json", 4)] {
            let index = run("a/", ending, most);
            let (entries, _) = page(&[("b", &index)], &all(200));
            assert_eq!(entries.len(), most, "{ending}");
            assert!(entries.iter().all(|entry| entry.rest.is_none()));
        }
    }

    #[test]
    fn a_longer_run_is_its_first_files_and_one_for_the_rest() {
        let index = run("nightly/", "log", 7);
        let (entries, next) = page(&[("b", &index)], &all(200));
        assert_eq!(
            words(&entries),
            [
                "b:nightly/000.log",
                "b:nightly/001.log",
                "b:nightly/002.log",
                "b:nightly/003.log +3 nightly/"
            ]
        );
        assert_eq!(next, None, "nothing comes after the run");
        let index = run("", "png", 30);
        let (entries, _) = page(&[("b", &index)], &all(200));
        assert_eq!(entries.len(), 24);
        assert_eq!(words(&entries)[23], "b:023.png +6 ");
    }

    /// Of a folder with more than 40 files the older ones are only counted.
    #[test]
    fn the_rest_counts_the_files_that_are_not_kept() {
        let index = run("nightly/", "log", 1_000);
        let (entries, _) = page(&[("b", &index)], &all(200));
        assert_eq!(entries.len(), 4);
        assert_eq!(entries[3].rest.as_ref().unwrap().files, 996);
        // Pictures and other files in turn: no run, and the last one kept
        // stands for the older ones.
        let mut index = Index::new(100_000, RandomState::new());
        for n in 0..100 {
            let ending = ["png", "json"][n % 2];
            put(&mut index, &format!("mixed/{n}.{ending}"), -(n as i64));
        }
        let (entries, _) = page(&[("b", &index)], &all(200));
        assert_eq!(entries.len(), 40);
        assert!(entries[..39].iter().all(|entry| entry.rest.is_none()));
        assert_eq!(entries[39].rest.as_ref().unwrap().files, 60);
    }

    #[test]
    fn another_folder_bucket_or_kind_ends_a_run() {
        let logs = |folder: &str| -> Vec<(String, i64)> {
            (0..8)
                .map(|n| (format!("{folder}{n}.log"), -10 * n))
                .collect()
        };
        let build = |files: &[(String, i64)]| {
            let files: Vec<(&str, i64)> = files.iter().map(|(k, s)| (k.as_str(), *s)).collect();
            index(&files)
        };
        for (other_bucket, key) in [(false, "b/x.log"), (false, "a/x.png"), (true, "a/x.log")] {
            let mut files = logs("a/");
            let mut other = Vec::new();
            if other_bucket { &mut other } else { &mut files }.push((key.to_string(), -35));
            let (first, second) = (build(&files), build(&other));
            let (entries, _) = page(&[("b", &first), ("c", &second)], &all(200));
            // 0 to 3, the other, 4 to 7.
            assert_eq!(entries.len(), 9, "{key}");
            assert!(entries.iter().all(|entry| entry.rest.is_none()));
        }
    }

    #[test]
    fn the_content_type_says_what_a_file_is_and_else_its_ending() {
        let file = |key: &str, kind: Option<&str>| File {
            key: key.into(),
            etag: String::new(),
            size: 1,
            last_modified: at(0),
            content_type: kind.map(str::to_string),
        };
        for (key, kind, picture) in [
            ("a/photo", Some("image/png"), true),
            ("a/clip", Some("Video/MP4"), true),
            ("a/photo.JPG", None, true),
            ("a/photo.jpg", Some("application/octet-stream"), true),
            ("a/photo.jpg", Some("text/plain"), false),
            ("a.png/readme", None, false),
            ("a/notes.md", None, false),
            ("png", None, false),
        ] {
            assert_eq!(is_picture(&file(key, kind)), picture, "{key} {kind:?}");
        }
    }

    /// Buckets with runs of every length, files of the same second, and
    /// folders of more than 40 files.
    fn mess(random: &mut impl Rng, per_folder: usize) -> Vec<(String, Index)> {
        (0..3)
            .map(|bucket| {
                let mut index = Index::new(100_000, RandomState::new());
                for folder in ["", "a/", "logs/", "logs/old/"] {
                    let start = random.gen_range(0..200);
                    let files = random.gen_range(0..per_folder);
                    for n in 0..files {
                        let ending = if folder == "a/" || random.gen_bool(0.05) {
                            "png"
                        } else {
                            "log"
                        };
                        let second = start + random.gen_range(0..60) / 2;
                        put(&mut index, &format!("{folder}{n}.{ending}"), second);
                    }
                }
                (format!("bucket-{bucket}"), index)
            })
            .collect()
    }

    fn sources(buckets: &[(String, Index)]) -> Vec<(&str, &Index)> {
        buckets
            .iter()
            .map(|(name, index)| (name.as_str(), index))
            .collect()
    }

    #[test]
    fn pages_of_any_size_are_the_one_answer_cut() {
        for seed in 0..60 {
            let mut random = rand::rngs::StdRng::seed_from_u64(seed);
            let buckets = mess(&mut random, 70);
            let sources = sources(&buckets);
            for per_bucket in [None, Some(6), Some(30)] {
                let whole = through(&sources, usize::MAX, per_bucket);
                for limit in [1, 2, 3, 5, 23, 24, 25, 60] {
                    let paged = through(&sources, limit, per_bucket);
                    assert_eq!(words(&paged), words(&whole), "seed {seed}, {limit}");
                }
                if let Some(most) = per_bucket {
                    for (name, _) in &buckets {
                        let own = whole.iter().filter(|entry| entry.bucket == *name);
                        assert!(own.count() <= most as usize);
                    }
                }
            }
        }
    }

    /// Files arrive between the pages, in the very folder whose run crosses
    /// the page too: each file that was there is shown once or stood for
    /// once, and what arrived waits for a new first page.
    #[test]
    fn arrivals_between_pages_repeat_and_lose_nothing() {
        for seed in 0..60 {
            let mut random = rand::rngs::StdRng::seed_from_u64(seed);
            let mut buckets = mess(&mut random, 25);
            let there: usize = buckets.iter().map(|(_, index)| index.len()).sum();
            let limit = random.gen_range(1..30);
            let (mut shown, mut stood_for) = (std::collections::HashSet::new(), 0);
            let (mut before, mut now) = (None, 1_000);
            loop {
                let query = Query {
                    limit,
                    before,
                    ..Query::default()
                };
                let (entries, next) = page(&sources(&buckets), &query);
                for entry in entries {
                    assert!(!entry.file.key.contains("new"), "seed {seed}");
                    stood_for += entry.rest.map_or(0, |rest| rest.files as usize);
                    assert!(
                        shown.insert((entry.bucket, entry.file.key)),
                        "seed {seed}: shown twice"
                    );
                }
                before = next;
                if before.is_none() {
                    break;
                }
                now += 1;
                let (_, index) = &mut buckets[random.gen_range(0..3)];
                put(index, &format!("logs/new-{now}.log"), now);
            }
            assert_eq!(shown.len() + stood_for, there, "seed {seed}");
        }
    }

    #[test]
    fn covers_take_the_newest_of_each_bucket() {
        let busy = run("a/", "png", 20);
        let quiet = index(&[("one.pdf", -900), ("two.pdf", -950)]);
        let query = Query {
            limit: 200,
            per_bucket: Some(6),
            before: None,
        };
        let (entries, next) = page(&[("busy", &busy), ("quiet", &quiet)], &query);
        let words = words(&entries);
        assert_eq!(words.len(), 8);
        assert_eq!(
            words[5..],
            ["busy:a/005.png", "quiet:one.pdf", "quiet:two.pdf"]
        );
        assert_eq!(next, None);
    }

    #[test]
    fn a_cursor_that_is_none_is_refused() {
        for text in ["", "nonsense", "e30", "eyJzIjoxfQ"] {
            assert_eq!(Cursor::decode(text), None, "{text}");
        }
    }

    #[test]
    fn a_cursor_with_numbers_no_page_gives_is_refused_or_harmless() {
        let index = run("in/", "txt", 10);
        let (_, next) = page(&[("a", &index)], &all(2));
        let mut cursor = next.unwrap();
        let decode = |cursor: &Cursor| Cursor::decode(&cursor.encode());
        for (pictures, most) in [(false, OTHERS_IN_A_RUN), (true, PICTURES_IN_A_RUN)] {
            cursor.pictures = pictures;
            cursor.run = most - 1;
            assert!(decode(&cursor).is_some());
            for run in [most, u32::MAX] {
                cursor.run = run;
                assert_eq!(decode(&cursor), None, "{run}");
            }
        }
        cursor.run = 0;
        cursor.counts = BTreeMap::from([("a".to_string(), u32::MAX)]);
        let query = Query {
            before: decode(&cursor),
            ..all(3)
        };
        assert_eq!(page(&[("a", &index)], &query).0.len(), 3);
    }
}
