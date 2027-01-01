//! What the worker writes down: the place of each account it read for, who
//! observes, and how the last look went. A small file beside the store of the
//! watches, which stays closed.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fmt::Write as _;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use chrono::{DateTime, TimeDelta, Utc};
use serde::{Deserialize, Serialize};

use super::place::Place;
use super::{LONGEST_WAIT, delta};

/// Why the last look brought nothing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Trouble {
    /// GitHub does not let this token read notifications.
    pub refused: bool,
    /// In plain words.
    pub problem: String,
    /// How many looks failed in a row.
    pub failures: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Look {
    /// The digest of the token it was made with.
    pub key: Option<String>,
    /// When the next one is due, by this computer's clock.
    pub next: DateTime<Utc>,
    pub trouble: Option<Trouble>,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Book {
    /// By login.
    pub places: BTreeMap<String, Place>,
    /// Who observes or did so shortly before, and when each was last there.
    pub observers: BTreeMap<String, DateTime<Utc>>,
    pub last_look: Option<Look>,
    /// When GitHub last answered.
    pub answered_at: Option<DateTime<Utc>>,
}

impl Book {
    /// Another token is looked with at once. A time further away than any wait
    /// is from a clock that was wrong.
    pub fn due(&self, key: Option<&str>, now: DateTime<Utc>) -> bool {
        self.last_look.as_ref().is_none_or(|look| {
            look.key.as_deref() != key
                || look.next <= now
                || look.next > now + delta(LONGEST_WAIT * 2)
        })
    }

    /// Whose token this is, when that is known.
    pub fn login_of(&self, key: &str) -> Option<String> {
        let mut places = self.places.iter();
        places
            .find(|(_, place)| place.key == key)
            .map(|(login, _)| login.clone())
    }

    /// Notes who is `here` and who `left` when. Who does not come back within
    /// `grace` is forgotten, and nothing waits for it any longer.
    pub fn attend(
        &mut self,
        here: &[String],
        left: BTreeMap<String, DateTime<Utc>>,
        grace: TimeDelta,
        now: DateTime<Utc>,
    ) {
        self.observers.extend(left);
        self.observers.retain(|_, at| now - *at < grace);
        self.observers
            .extend(here.iter().map(|id| (id.clone(), now)));
        self.release();
    }

    /// The engine doesn't know this observer.
    pub fn forget(&mut self, observer: &str) {
        self.observers.remove(observer);
        self.release();
    }

    fn release(&mut self) {
        let Self {
            places, observers, ..
        } = self;
        for place in places.values_mut() {
            place.wait_only_for(|id| observers.contains_key(id));
        }
    }

    pub fn trim(&mut self, now: DateTime<Utc>) {
        for place in self.places.values_mut() {
            place.trim(now);
        }
    }
}

/// What the name of a file that was put aside goes on with.
const UNREADABLE: &str = "unreadable-";

/// Where the book is kept.
pub(super) struct Store(PathBuf);

/// The store while one worker has it. The lock goes with it.
pub(super) struct Opened {
    path: PathBuf,
    _lock: File,
}

impl Store {
    /// Beside the store of the watches (`webhooks.storage_path`), one for each
    /// configuration, whose id can be any text.
    pub fn beside(storage: &str, config_id: &str) -> Self {
        let mut name = String::from("on-notification-");
        for byte in config_id.bytes() {
            if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_') {
                name.push(char::from(byte));
            } else {
                // Writing to a String does not fail.
                let _ = write!(name, "%{byte:02X}");
            }
        }
        Self(Path::new(storage).with_file_name(name + ".json"))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    fn folder(&self) -> &Path {
        let folder = self.0.parent();
        let folder = folder.filter(|at| !at.as_os_str().is_empty());
        folder.unwrap_or(Path::new("."))
    }

    /// What went with a file that could not be read, for as long as somebody
    /// leaves it in the folder. The folder says so itself: a note of the
    /// worker's own could be lost before it is written down.
    pub fn loss(&self) -> Option<String> {
        let kept = self.kept();
        if kept.is_empty() {
            return None;
        }
        let kept: Vec<String> = kept.iter().map(|at| at.display().to_string()).collect();
        Some(format!(
            "The file that says how far the worker read the notifications could not be read. It is kept as {}. What nobody had heard by then is not told any more, so look at your notifications on GitHub once; the worker goes on from its next look that GitHub answers. To use a mended file, stop the worker, put the file back as {} and start the worker. To end this message, delete what is kept.",
            kept.join(", "),
            self.0.display()
        ))
    }

    /// The files that were put aside.
    fn kept(&self) -> Vec<PathBuf> {
        let Some(name) = self.0.file_stem().and_then(OsStr::to_str) else {
            return Vec::new();
        };
        let start = format!("{name}.{UNREADABLE}");
        let Ok(files) = fs::read_dir(self.folder()) else {
            return Vec::new();
        };
        let mut kept: Vec<PathBuf> = files
            .flatten()
            .map(|file| file.file_name())
            .filter(|file| file.to_str().is_some_and(|file| file.starts_with(&start)))
            .map(|file| self.0.with_file_name(file))
            .collect();
        kept.sort();
        kept
    }

    /// `None` while another worker has it.
    pub fn open(&self) -> io::Result<Option<Opened>> {
        make_folder(self.folder())?;
        let mut options = OpenOptions::new();
        options.create(true).append(true);
        let lock = open_private(&mut options, &self.0.with_extension("lock"))?;
        match lock.try_lock() {
            Ok(()) => Ok(Some(Opened {
                path: self.0.clone(),
                _lock: lock,
            })),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(e)) => Err(e),
        }
    }
}

impl Opened {
    pub fn load(&self) -> io::Result<Book> {
        let text = match fs::read(&self.path) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Book::default()),
            Err(e) => return Err(e),
        };
        serde_json::from_slice(&text).or_else(|e| self.begin_again(&e))
    }

    /// The next save would write over a file that cannot be read, and somebody
    /// may still mend it. Without a place for it the worker does not go on.
    fn begin_again(&self, e: &serde_json::Error) -> io::Result<Book> {
        let now = Utc::now().format("%Y%m%dT%H%M%SZ");
        let mut aside = self.path.with_extension(format!("{UNREADABLE}{now}.json"));
        let mut more = 1;
        while aside.exists() {
            more += 1;
            aside = self
                .path
                .with_extension(format!("{UNREADABLE}{now}-{more}.json"));
        }
        fs::rename(&self.path, &aside).map_err(|no| {
            // Without the words of `e`, which can quote what is in the file.
            let (line, column) = (e.line(), e.column());
            let why = format!(
                "it is damaged at line {line}, column {column}, and cannot be put aside: {no}"
            );
            io::Error::new(no.kind(), why)
        })?;
        tracing::warn!(error = %e, file = %self.path.display(), kept = %aside.display(), "the place of the GitHub notifications is unreadable; starting from now");
        Ok(Book::default())
    }

    /// Whole or not at all, whenever the worker stops.
    pub fn save(&self, book: &Book) -> io::Result<()> {
        let new = self.path.with_extension("new");
        let mut options = OpenOptions::new();
        options.create(true).write(true).truncate(true);
        let mut file = open_private(&mut options, &new)?;
        file.write_all(&serde_json::to_vec(book)?)?;
        file.sync_all()?;
        fs::rename(new, &self.path)
    }
}

/// The names of private repositories are in it: only for the worker's user.
fn open_private(options: &mut OpenOptions, path: &Path) -> io::Result<File> {
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(options, 0o600);
    options.open(path)
}

fn make_folder(folder: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(folder)
}
