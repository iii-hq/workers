//! Instance snapshots. All paths except the approved repository selection
//! come from the host. Neither RPC inputs nor settings can select source files.
pub mod fault;
pub mod keys;
pub mod objects;
pub mod restic;
pub mod schedule;
pub mod snapshot;

use anyhow::{Result, ensure};
use fault::{Explain, Fault, fault};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    env, fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

static STOPPING: AtomicBool = AtomicBool::new(false);

/// Abandon the current job, so a stopped worker leaves no restic process and
/// no decrypted restore behind.
pub fn stop() {
    STOPPING.store(true, Ordering::Relaxed);
}
pub(crate) fn ensure_running() -> Result<()> {
    ensure!(
        !STOPPING.load(Ordering::Relaxed),
        fault(
            "STOPPED",
            "the worker was stopped before it was done; try again"
        )
    );
    Ok(())
}

#[derive(Clone, Deserialize, Serialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    /// Where to send backups. Use local for a second folder or an approved restic SFTP or S3 address.
    pub destination: String,
    /// Daily backup time on this computer (HH:MM). Leave blank for manual backups.
    #[schemars(regex(pattern = r"^(([01][0-9]|2[0-3]):[0-5][0-9])?$"))]
    pub daily_at: String,
    /// How many days of daily recovery points to keep. The latest three runs are always kept.
    #[schemars(range(min = 1, max = 3650))]
    pub keep_days: u16,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            destination: "local".into(),
            daily_at: "03:00".into(),
            keep_days: 14,
        }
    }
}
impl Settings {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            (1..=3650).contains(&self.keep_days),
            fault("INVALID_SETTINGS", "keep_days must be from 1 to 3650")
        );
        self.daily()?;
        Ok(())
    }

    /// The time of the daily backup, if there is one.
    pub fn daily(&self) -> Result<Option<chrono::NaiveTime>> {
        if self.daily_at.is_empty() {
            return Ok(None);
        }
        chrono::NaiveTime::parse_from_str(&self.daily_at, "%H:%M")
            .ok()
            .filter(|time| time.format("%H:%M").to_string() == self.daily_at)
            .map(Some)
            .ok_or_else(|| {
                fault(
                    "INVALID_SETTINGS",
                    "daily_at must be a time such as 03:00, or empty",
                )
            })
    }
}

#[derive(Default, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
pub struct Status {
    pub running: bool,
    pub local_only: bool,
    pub last_attempt: u64,
    /// When the files of the last snapshot were copied. For a coordinated one
    /// that is when it was prepared.
    pub last_backup: u64,
    pub last_verified: u64,
    pub bytes: u64,
    pub snapshot: String,
    /// Capture time of the most recent coordinated recovery point, in Unix seconds.
    pub checkpoint: u64,
    pub coordinated_snapshot: String,
    /// Which of `state` and `queue` that snapshot holds.
    pub coordinated_stores: Vec<String>,
    pub repository_id: String,
    /// How long that capture took, in milliseconds.
    pub checkpoint_ms: u64,
    /// What the last backup left out of `data`: browser profiles that were
    /// locked, and `storage` if the host omits it and its folder is there.
    pub left_out: Vec<String>,
    /// The last attempt checked an existing snapshot and took no backup.
    pub rehearsal: bool,
    /// Why the last backup, or a restore check after it, failed, and what to do.
    pub failure: Option<String>,
    /// What keeps the daily backup from running, although `daily_at` is set.
    pub schedule_problem: Option<String>,
}
impl Status {
    pub fn fail(&mut self, why: &Fault) {
        self.running = false;
        let subject = if self.rehearsal {
            CHECK
        } else {
            "The last backup"
        };
        // The failure of a backup outweighs that of a later check.
        if !self.rehearsal || self.failure.is_none() || self.check_failed() {
            self.failure = Some(format!("{subject} failed: {}", why.with_code()));
        }
    }

    /// A check that passes makes up for this failure, and not for a backup's.
    pub fn check_failed(&self) -> bool {
        self.failure
            .as_ref()
            .is_some_and(|text| text.starts_with(CHECK))
    }
}
const CHECK: &str = "The last restore check";

/// A variable of the worker's environment, or the empty value of its kind.
fn json<T: Default + serde::de::DeserializeOwned>(name: &str, kind: &str) -> Result<T> {
    let Some(value) = env::var_os(name) else {
        return Ok(T::default());
    };
    serde_json::from_slice(value.as_encoded_bytes())
        .explain("HOST_SETUP", || format!("{name} must be {kind}"))
}

#[derive(Clone)]
pub struct Host {
    pub project: PathBuf,
    pub home: PathBuf,
    pub restic: PathBuf,
    pub extra: BTreeMap<String, PathBuf>,
    pub approved: Vec<String>,
    pub prepare: Option<PathBuf>,
    pub omit_buckets: Vec<String>,
    /// Of `state`, `queue` and `storage`, those whose data is left out.
    pub omit_stores: Vec<String>,
}
impl Host {
    pub fn load() -> Result<Self> {
        let project = env::var_os("III_COMPOSE_DIR")
            .map(PathBuf::from)
            .unwrap_or(env::current_dir()?)
            .canonicalize()
            .explain("NO_PROJECT", || {
                "cannot open the project folder, III_COMPOSE_DIR".into()
            })?;
        let home = env::var_os("BACKUP_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| project.join(".backup"));
        // Restic runs in other directories, so a relative path must not reach it.
        // A bare name is looked up on PATH.
        let mut restic = env::var_os("BACKUP_RESTIC")
            .map(PathBuf::from)
            .unwrap_or_else(|| "restic".into());
        if restic.components().count() > 1 {
            restic = project.join(restic);
        }
        let host = Self {
            project,
            home,
            restic,
            extra: json("BACKUP_EXTRA", "a JSON map of labels to paths")?,
            approved: json("BACKUP_DESTINATIONS", "a JSON array of addresses")?,
            omit_buckets: json("BACKUP_OMIT_BUCKETS", "a JSON array of names")?,
            omit_stores: json("BACKUP_OMIT_STORES", "a JSON array of names")?,
            prepare: env::var_os("BACKUP_PREPARE").map(PathBuf::from),
        };
        for (name, path) in &host.extra {
            ensure!(
                !name.is_empty()
                    && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
                    && path.is_absolute(),
                fault(
                    "HOST_SETUP",
                    "a label in BACKUP_EXTRA may hold letters, digits and `-`, and its path must be absolute"
                )
            );
        }
        ensure!(
            host.omit_stores
                .iter()
                .all(|name| name == "storage" || snapshot::STORES.contains(&name.as_str())),
            fault(
                "HOST_SETUP",
                "BACKUP_OMIT_STORES may hold `state`, `queue` and `storage`"
            )
        );
        for name in &host.omit_buckets {
            // An empty name would match every bucket.
            ensure!(
                Path::new(name).file_name() == Some(name.as_ref()),
                fault(
                    "HOST_SETUP",
                    "BACKUP_OMIT_BUCKETS must hold names of directories in data/storage/buckets"
                )
            );
        }
        ensure!(
            host.home.is_absolute(),
            fault("HOST_SETUP", "BACKUP_HOME must be an absolute path")
        );
        Ok(host)
    }

    pub fn omits(&self, store: &str) -> bool {
        self.omit_stores.iter().any(|omit| omit == store)
    }

    pub fn repository(&self, setting: &Settings) -> Result<String> {
        setting.validate()?;
        let value = &setting.destination;
        if value == "local" {
            return Ok(self
                .home
                .join("repository")
                .to_str()
                .ok_or_else(|| fault("HOST_SETUP", "BACKUP_HOME must be valid UTF-8"))?
                .into());
        }
        ensure!(
            self.approved.contains(value)
                && (value.starts_with("sftp:") || value.starts_with("s3:https://"))
                && !value.contains(['\n', '\r', ' ', '\t'])
                && !value.starts_with("sftp:-"),
            fault(
                "DESTINATION_NOT_APPROVED",
                "the destination must be `local`, or an sftp: or s3:https:// address that is listed exactly in BACKUP_DESTINATIONS in the worker's environment"
            )
        );
        Ok(value.clone())
    }

    pub fn initialize(&self) -> Result<()> {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        let private = || "cannot use BACKUP_HOME as a folder of the worker's own".to_owned();
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.home)
            .explain("HOST_SETUP", private)?;
        let meta = self
            .home
            .symlink_metadata()
            .explain("HOST_SETUP", private)?;
        ensure!(
            meta.is_dir() && meta.permissions().mode() & 0o077 == 0,
            fault(
                "HOST_SETUP",
                "BACKUP_HOME must be a folder that only its owner can open (mode 0700), and not a link"
            )
        );
        Ok(())
    }
    // The shutdown helper is a separate process. An in-memory mutex alone
    // cannot protect the staging area across a restart.
    pub fn lock(&self) -> Result<Lock> {
        let file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.home.join("lock"))
            .explain("HOST_SETUP", || {
                "cannot open the lock file in BACKUP_HOME".into()
            })?;
        match file.try_lock() {
            Ok(()) => Ok(Lock(file)),
            Err(fs::TryLockError::WouldBlock) => Err(busy()),
            Err(fs::TryLockError::Error(error)) => Err(error).explain("HOST_SETUP", || {
                "cannot lock the file `lock` in BACKUP_HOME".into()
            }),
        }
    }
    pub fn status(&self) -> Result<Status> {
        let p = self.home.join("status.json");
        if !p.try_exists()? {
            return Ok(Status {
                local_only: true,
                ..Status::default()
            });
        }
        let unreadable = || "cannot read status.json in BACKUP_HOME".to_owned();
        let bytes = fs::read(p).explain("HOST_SETUP", unreadable)?;
        serde_json::from_slice(&bytes).explain("HOST_SETUP", unreadable)
    }
}
/// The lock on `BACKUP_HOME`, until it is dropped.
pub struct Lock(fs::File);

impl Drop for Lock {
    fn drop(&mut self) {
        // Closing the file is not enough: a program that is being started just
        // now shares it for a moment, and would keep the lock.
        let _ = self.0.unlock();
    }
}

pub fn busy() -> anyhow::Error {
    fault(
        "BUSY",
        "another backup, restore check or checkpoint is running; try again when it has ended",
    )
}
pub fn save<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let write = || -> Result<()> {
        let file = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
        serde_json::to_writer(file.as_file(), value)?;
        file.as_file().sync_all()?;
        file.persist(path).map_err(|e| e.error)?;
        Ok(())
    };
    write().explain("HOST_SETUP", || {
        "cannot write to BACKUP_HOME; check its disk space and owner".into()
    })
}
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
