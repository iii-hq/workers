//! What the worker writes down: the place of each account it read for, who
//! observes, and how the last look went. A small file beside the store of the
//! watches, which stays closed.

use std::collections::BTreeMap;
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

    /// `None` while another worker has it.
    pub fn open(&self) -> io::Result<Option<Opened>> {
        if let Some(folder) = self.0.parent().filter(|at| !at.as_os_str().is_empty()) {
            make_folder(folder)?;
        }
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
        Ok(serde_json::from_slice(&text).unwrap_or_else(|e| {
            tracing::warn!(error = %e, "the place of the GitHub notifications is unreadable; starting from now");
            Book::default()
        }))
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
