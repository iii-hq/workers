//! The vault in memory: every operation runs under one lock, writes go to a
//! copy that replaces the in-memory vault only after it is on disk. A worker
//! that keeps a value is never asked while the lock is held. The env
//! store's operations take the same lock: its grants live in the vault, its
//! values in `.env`.
mod once;
mod saved;
mod values;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use chrono::{SecondsFormat, Utc};
use tokio::sync::{Mutex, MutexGuard};

use crate::access::is_authorized;
use crate::api::{
    DetectResponse, DetectResult, DetectedSource, KeyHealth, KeySourceKind, ManagerInfo,
    SecretMeta, StatusResponse, StoreKind,
};
use crate::backend::{Caller, DEFAULT_TIMEOUT_MS, MIN_TIMEOUT_MS, Target};
use crate::config::SecretsConfig;
use crate::crypto::MasterKey;
use crate::detect::Found;
use crate::envstore::EnvSource;
use crate::error::{SecretsError, codes};
use crate::events::{ChangeAction, ChangedEvent};
use crate::fsutil;
use crate::keys::{self, EnvKey, KeyRequest};
use crate::names::{self, check_new_name, mask, normalize_consumers, validate_name};
use crate::once::file::ONCE_FILE;
use crate::secret::SecretString;
use crate::vault::{EnvGrant, RemoteValue, SecretRecord, VAULT_FILE, Vault};
use values::{Placed, Remotes, Values};

pub const MAX_VALUE_BYTES: usize = 64 * 1024;
const MAX_DESCRIPTION_CHARS: usize = 1024;
pub const MAX_DETECT_NAMES: usize = 64;
/// How often a write to a worker starts over when its vault, or the worker
/// its value belongs with, changed while that worker was asked.
const ATTEMPTS: usize = 3;

/// Resolved filesystem locations for one configuration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StorePaths {
    pub data_dir: PathBuf,
    /// Configured `key_file`, resolved.
    pub key_file: Option<PathBuf>,
    /// `${XDG_CONFIG_HOME:-~/.config}/iii/secrets`.
    pub key_dir: Option<PathBuf>,
    /// `III_COMPOSE_DIR`, when the worker runs under Compose.
    pub project_dir: Option<PathBuf>,
    /// The project's `.env`: where the env store reads and writes.
    pub dotenv: Option<PathBuf>,
}

impl StorePaths {
    pub fn from_config(config: &SecretsConfig) -> Self {
        Self {
            data_dir: iii_worker_paths::resolve_path(&config.data_dir),
            key_file: config
                .key_file
                .as_deref()
                .map(iii_worker_paths::resolve_path),
            key_dir: keys::default_key_dir(),
            project_dir: std::env::var_os(iii_worker_paths::COMPOSE_DIR_ENV)
                .filter(|dir| !dir.is_empty())
                .map(PathBuf::from),
            dotenv: Some(iii_worker_paths::resolve_path(&config.env_file)),
        }
    }

    pub fn vault_path(&self) -> PathBuf {
        self.data_dir.join(VAULT_FILE)
    }

    pub fn once_path(&self) -> PathBuf {
        self.data_dir.join(ONCE_FILE)
    }

    pub fn key_path(&self, vault_id: &str) -> Option<PathBuf> {
        keys::key_file_path(self.key_file.as_deref(), self.key_dir.as_deref(), vault_id)
    }
}

pub struct Store {
    env_key: EnvKey,
    /// Whether the env store falls back to this worker's environment.
    process_env: bool,
    /// Shared with the background drops, which check under it that no
    /// record points at an item before they drop it.
    state: std::sync::Arc<Mutex<State>>,
    /// Reaches the workers that keep values outside the vault.
    caller: Option<std::sync::Arc<dyn Caller>>,
    /// The configured worker's `timeout_ms`, 0 for none: a copy of
    /// `State::backend` that a compare-and-set reads before it has the lock,
    /// to bound its wait for it.
    budget_ms: AtomicU64,
    /// Whether the vault may hold a value a worker keeps: so a
    /// compare-and-set's first wait for the lock is bounded even with no
    /// worker configured. Kept by [`State`].
    worker_held: std::sync::Arc<AtomicBool>,
    /// Wakes [`Store::erase_on_time`]: one-use values were saved, or the
    /// store looks at another file now.
    once_changed: tokio::sync::Notify,
    /// The background drops started so far, for tests to wait on.
    #[cfg(test)]
    drops: std::sync::Mutex<Vec<tokio::task::JoinHandle<()>>>,
}

/// What the env store last saw of a shared variable: a digest of its value,
/// `None` while it is unset. Kept in memory only.
type Seen = Option<[u8; 32]>;

struct State {
    paths: StorePaths,
    /// The worker new vault secrets keep their values in; `None`: the vault.
    /// Kept with the paths so a reload changes both at once.
    backend: Option<Target>,
    /// Loaded on first use; `None` again after a reconfiguration.
    vault: Option<Vault>,
    key: Option<MasterKey>,
    /// Per shared variable; filled by the first scan.
    env_seen: HashMap<String, Seen>,
    /// [`Store::worker_held`]: true until the vault is loaded, then whether
    /// it holds a value a worker keeps.
    worker_held: std::sync::Arc<AtomicBool>,
}

impl State {
    fn new(
        paths: StorePaths,
        backend: Option<Target>,
        worker_held: std::sync::Arc<AtomicBool>,
    ) -> Self {
        worker_held.store(true, Ordering::Relaxed);
        Self {
            paths,
            backend,
            worker_held,
            vault: None,
            key: None,
            env_seen: HashMap::new(),
        }
    }

    /// Load the vault, creating an empty one (a fresh `vault_id`) only when
    /// the file does not exist. An unreadable file stays an error.
    fn vault(&mut self) -> Result<&Vault, SecretsError> {
        if self.vault.is_none() {
            let path = self.paths.vault_path();
            let vault = match Vault::load(&path)? {
                Some(vault) => vault,
                None => {
                    let vault = Vault::new();
                    vault.save(&path)?;
                    tracing::info!(path = %path.display(), "created empty vault");
                    vault
                }
            };
            self.worker_held
                .store(vault.holds_worker_values(), Ordering::Relaxed);
            self.vault = Some(vault);
        }
        Ok(self.vault.as_ref().expect("vault loaded above"))
    }

    /// The master key for the loaded vault. `create` lets a write generate
    /// the key file, which only ever happens for a vault that has never
    /// sealed a value. The first key used is pinned in the header: at once
    /// for a vault that already holds values, with the first record for one
    /// that does not (see [`State::commit`]), so a write that fails first
    /// pins nothing. A one-use value pins nothing either: it is gone within a
    /// day. While one waits, no other key file is made.
    fn key(&mut self, env: &EnvKey, create: bool) -> Result<&MasterKey, SecretsError> {
        if self.key.is_none() {
            let vault = self.vault()?.clone();
            let sealed = !vault.secrets.is_empty() || self.once_waits();
            let file = self.paths.key_path(&vault.vault_id);
            let loaded = keys::load_master_key(KeyRequest {
                env,
                file: file.as_deref(),
                key_check: vault.key_check.as_deref(),
                create: create && vault.secrets.is_empty(),
                sealed,
                project_dir: self.paths.project_dir.as_deref(),
                tighten: true,
            })?;
            // A header without a check pins the first key used: make sure it
            // is the one that sealed the stored values first.
            if vault.key_check.is_none() && !vault.opens_with(&loaded.key) {
                return Err(SecretsError::new(
                    codes::KEY_MISMATCH,
                    "the master key opens none of the values stored in this vault: it is another key, or every one of them is damaged. Set the key they were sealed with, or restore vault.json; only if you are sure of the key, delete the damaged secrets and store them again",
                ));
            }
            if loaded.created
                && let Some(file) = &file
            {
                tracing::info!(path = %file.display(), "created master key file");
            }
            if vault.key_check.is_none() && !vault.secrets.is_empty() {
                let mut next = vault;
                next.key_check = Some(loaded.key.key_check());
                self.commit(next)?;
            }
            self.key = Some(loaded.key);
        }
        Ok(self.key.as_ref().expect("key loaded above"))
    }

    fn commit(&mut self, mut next: Vault) -> Result<(), SecretsError> {
        if next.key_check.is_none()
            && !next.secrets.is_empty()
            && let Some(key) = &self.key
        {
            next.key_check = Some(key.key_check());
        }
        next.version = next.format_version();
        next.save(&self.paths.vault_path())?;
        self.worker_held
            .store(next.holds_worker_values(), Ordering::Relaxed);
        self.vault = Some(next);
        Ok(())
    }
}

/// One write of a vault secret: its value, and the allowlist and description
/// to set (`None` keeps the current ones).
struct Write<'a> {
    name: &'a str,
    value: &'a SecretString,
    consumers: Option<Vec<String>>,
    description: Option<Option<String>>,
    /// The worker that creates it with `secrets::compare-and-set`, kept
    /// as `created_by` on a new record.
    created_by: Option<&'a str>,
    /// Refuses the write on the record as it is under the vault lock
    /// (`None` when there is none), checked again at the commit.
    check: Option<&'a RecordCheck<'a>>,
}

/// A caller check on a record as it is under the vault lock.
pub type RecordCheck<'f> =
    dyn Fn(Option<&SecretRecord>) -> Result<(), SecretsError> + Send + Sync + 'f;

/// An item a worker keeps that no record points at, to drop once the vault
/// lock is released.
struct Orphan {
    name: String,
    remote: RemoteValue,
    /// The vault's directory, when a commit is what stopped pointing at the
    /// item: it is dropped only once that commit is durable, since a vault
    /// that came back without it would point at the item again. `None` for
    /// an item no saved record ever pointed at.
    committed_in: Option<PathBuf>,
}

impl Orphan {
    /// An item written for `name` that no saved record points at.
    fn unsaved(name: &str, remote: RemoteValue) -> Self {
        Self {
            name: name.to_owned(),
            remote,
            committed_in: None,
        }
    }
}

/// Apply `write` to the record of `write.name` as it is now, with its value
/// already `placed` (or sealed here), and commit. Every worker call is made
/// before: this runs under the vault lock and asks no worker. Until a saved
/// record points at a new item, `to_drop` holds it; once one does, the item
/// the record pointed at before, if any.
fn commit_write(
    state: &mut State,
    env_key: &EnvKey,
    write: Write<'_>,
    placed: Placed,
    to_drop: &mut Option<Orphan>,
) -> Result<(SecretMeta, ChangedEvent), SecretsError> {
    let Write {
        name,
        value,
        consumers,
        description,
        created_by,
        check,
    } = write;
    if let Some(check) = check {
        check(state.vault()?.secrets.get(name))?;
    }
    let new_item = match &placed {
        Placed::Kept(remote) => Some(remote.clone()),
        Placed::Sealed => None,
    };
    *to_drop = new_item.clone().map(|remote| Orphan::unsaved(name, remote));
    let fingerprint = state
        .key(env_key, true)?
        .fingerprint(value.expose().as_bytes());
    let at = now();
    let mut next = state.vault()?.clone();
    let before = next
        .secrets
        .get(name)
        .and_then(|record| record.backend.clone());
    // A backend that hands out a reference already in use broke the
    // contract: the item behind it now holds this value. Nothing is saved,
    // and nothing is dropped, since another record may point at that item.
    if let Some(new) = &new_item
        && in_use(&next, new)
    {
        *to_drop = None;
        return Err(crate::backend::reused_reference(&new.worker));
    }
    let action = match next.secrets.get_mut(name) {
        Some(record) => {
            placed.apply(state, env_key, record, value)?;
            if let Some(consumers) = consumers {
                record.consumers = consumers;
            }
            if let Some(description) = description {
                record.description = description;
            }
            record.hint = mask(value.expose());
            record.fingerprint = fingerprint.clone();
            record.updated_at = at.clone();
            ChangeAction::Rotated
        }
        None => {
            let mut record = SecretRecord {
                name: name.to_owned(),
                description: description.flatten(),
                consumers: consumers.unwrap_or_default(),
                created_at: at.clone(),
                updated_at: at.clone(),
                last_resolved_at: None,
                last_resolved_by: None,
                handed_out: Vec::new(),
                created_by: created_by.map(str::to_owned),
                hint: mask(value.expose()),
                fingerprint: fingerprint.clone(),
                nonce: String::new(),
                ciphertext: String::new(),
                backend: None,
            };
            placed.apply(state, env_key, &mut record, value)?;
            next.secrets.insert(name.to_owned(), record);
            ChangeAction::Created
        }
    };
    let meta = next.secrets[name].meta();
    // Only once the vault has saved the record is the item it pointed at
    // before dropped; if it cannot, the new item is dropped and the old one
    // kept. The caller drops either in the background, once the vault lock
    // is released.
    state.commit(next)?;
    *to_drop = before
        .filter(|before| new_item.as_ref() != Some(before))
        .map(|remote| Orphan {
            name: name.to_owned(),
            remote,
            committed_in: Some(state.paths.data_dir.clone()),
        });
    Ok((
        meta,
        ChangedEvent::new(name, action, Some(fingerprint), &at),
    ))
}

/// Whether a record in `vault` points at `remote`.
fn in_use(vault: &Vault, remote: &RemoteValue) -> bool {
    vault
        .secrets
        .values()
        .any(|record| record.backend.as_ref() == Some(remote))
}

/// Whether `remote`, written for `name` while the vault lock was released,
/// still belongs where it went: the vault is still the one at `paths`, and
/// its record of `name` (or, without one, the setting for new secrets) still
/// keeps the value with that worker. A reload, or a write that made the
/// secret elsewhere meanwhile, means the write starts over.
fn still_placed(
    state: &mut State,
    paths: &StorePaths,
    name: &str,
    remote: &RemoteValue,
) -> Result<bool, SecretsError> {
    if state.paths != *paths {
        return Ok(false);
    }
    let configured = state.backend.clone();
    let remotes = Remotes {
        caller: None,
        configured: configured.as_ref(),
    };
    let record = state.vault()?.secrets.get(name);
    Ok(Values::at(record, remotes).worker() == Some(remote.worker.as_str()))
}

/// A write that found its vault, or the worker its value belongs with,
/// changed every time it asked a worker.
fn kept_changing() -> SecretsError {
    SecretsError::new(
        codes::SECRET_BACKEND_UNAVAILABLE,
        "the vault kept changing while the worker that keeps the value was asked; try again",
    )
}

/// Who may compare-and-set a secret whose record is `record`, or, when
/// there is none, that would be created with `consumers`.
fn swap_grants<'a>(
    record: Option<&'a SecretRecord>,
    consumers: Option<&'a [String]>,
) -> &'a [String] {
    record
        .map(|record| record.consumers.as_slice())
        .unwrap_or_else(|| consumers.unwrap_or_default())
}

/// The secret's worker item, if any: what a compare-and-set compared, and
/// must still find when it commits.
fn item_of(record: Option<&SecretRecord>) -> Option<Option<&RemoteValue>> {
    record.map(|record| record.backend.as_ref())
}

/// The record of `name` if `caller` is among its consumers.
fn authorized_record(
    state: &mut State,
    name: &str,
    caller: Option<&str>,
) -> Result<SecretRecord, SecretsError> {
    let record = state
        .vault()?
        .secrets
        .get(name)
        .cloned()
        .ok_or_else(|| SecretsError::not_found(name))?;
    if !is_authorized(&record.consumers, caller) {
        return Err(forbidden(
            StoreKind::Vault,
            name,
            caller,
            record.consumers.is_empty(),
        ));
    }
    Ok(record)
}

/// Record who resolved `name`, and when. Bookkeeping only: a failed write
/// never withholds an authorized value.
fn note_resolution(state: &mut State, name: &str, caller: Option<&str>) {
    let Ok(vault) = state.vault() else {
        return;
    };
    let mut next = vault.clone();
    if let Some(record) = next.secrets.get_mut(name) {
        record.last_resolved_at = Some(now());
        record.last_resolved_by = caller.map(str::to_owned);
    }
    if let Err(error) = state.commit(next) {
        tracing::warn!(error = %error, "could not record the resolution");
    }
}

fn now() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn digest(value: &SecretString) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    Sha256::digest(value.expose().as_bytes()).into()
}

fn validate_value(value: &SecretString) -> Result<(), SecretsError> {
    if value.is_blank() {
        return Err(SecretsError::invalid_request("value must not be empty"));
    }
    if value.expose().len() > MAX_VALUE_BYTES {
        return Err(SecretsError::invalid_request(format!(
            "value must be at most {MAX_VALUE_BYTES} bytes"
        )));
    }
    Ok(())
}

/// `None`: keep. `Some(None)`: clear. `Some(Some(text))`: replace.
fn normalize_description(
    description: Option<String>,
) -> Result<Option<Option<String>>, SecretsError> {
    let Some(description) = description else {
        return Ok(None);
    };
    let description = description.trim();
    if description.chars().count() > MAX_DESCRIPTION_CHARS {
        return Err(SecretsError::invalid_request(format!(
            "description must be at most {MAX_DESCRIPTION_CHARS} characters"
        )));
    }
    Ok(Some(
        (!description.is_empty()).then(|| description.to_owned()),
    ))
}

/// Validated, de-duplicated names for `secrets::detect`.
pub fn validate_detect_names(names: Vec<String>) -> Result<Vec<String>, SecretsError> {
    let mut out: Vec<String> = Vec::with_capacity(names.len());
    for name in names {
        validate_name(&name)?;
        if !out.contains(&name) {
            out.push(name);
        }
    }
    if out.len() > MAX_DETECT_NAMES {
        return Err(SecretsError::invalid_request(format!(
            "at most {MAX_DETECT_NAMES} names per call"
        )));
    }
    Ok(out)
}

impl Store {
    pub fn new(paths: StorePaths, env_key: EnvKey) -> Self {
        let worker_held = std::sync::Arc::new(AtomicBool::new(true));
        Self {
            env_key,
            process_env: true,
            state: std::sync::Arc::new(Mutex::new(State::new(paths, None, worker_held.clone()))),
            caller: None,
            budget_ms: AtomicU64::new(0),
            worker_held,
            once_changed: tokio::sync::Notify::new(),
            #[cfg(test)]
            drops: std::sync::Mutex::default(),
        }
    }

    /// Reach workers that keep values (`backend: worker`) through `caller`.
    pub fn with_caller(mut self, caller: std::sync::Arc<dyn Caller>) -> Self {
        self.caller = Some(caller);
        self
    }

    /// Keep new vault secrets' values in `target`, or in the vault (`None`).
    /// Secrets that already exist stay where they are.
    pub async fn set_backend(&self, target: Option<Target>) {
        let mut state = self.state.lock().await;
        self.note_budget(target.as_ref());
        state.backend = target;
    }

    fn note_budget(&self, target: Option<&Target>) {
        self.budget_ms.store(
            target.map_or(0, |target| target.timeout_ms),
            Ordering::Relaxed,
        );
    }

    /// The vault lock, waited for until `deadline` at most (no limit for
    /// `None`): a compare-and-set's waits count against its budget whenever
    /// a worker may keep the value.
    async fn lock_by(
        &self,
        deadline: Option<Instant>,
    ) -> Result<MutexGuard<'_, State>, SecretsError> {
        let Some(deadline) = deadline else {
            return Ok(self.state.lock().await);
        };
        tokio::time::timeout_at(deadline.into(), self.state.lock())
            .await
            .map_err(|_| {
                SecretsError::new(
                    codes::SECRET_BACKEND_UNAVAILABLE,
                    "the vault was busy for all the time this call may take",
                )
            })
    }

    /// Who reaches values outside the vault, with `configured` (read under
    /// the vault lock) as the worker new secrets go to.
    fn remotes<'a>(&'a self, configured: &'a Option<Target>) -> Remotes<'a> {
        Remotes {
            caller: self.caller.as_deref(),
            configured: configured.as_ref(),
        }
    }

    /// Ask the worker that kept `orphan`'s value to drop it, in the
    /// background: the reply, and the `secrets::on-changed` that follows it,
    /// wait for no worker. Only for an item the committed vault no longer
    /// points at, and only once that commit is durable; an item no saved
    /// record pointed at, only while no record of the vault points at it.
    /// An item that is not dropped is logged.
    fn drop_in_background(&self, configured: Option<Target>, orphan: Option<Orphan>) {
        let Some(Orphan {
            name,
            remote,
            committed_in,
        }) = orphan
        else {
            return;
        };
        let caller = self.caller.clone();
        let state = self.state.clone();
        let task = tokio::spawn(async move {
            let remotes = Remotes {
                caller: caller.as_deref(),
                configured: configured.as_ref(),
            };
            match committed_in {
                Some(dir) => {
                    if let Err(error) = fsutil::sync_dir(&dir) {
                        tracing::warn!(
                            name,
                            worker = remote.worker,
                            code = codes::VAULT_ERROR,
                            error = %error.kind(),
                            "left this secret's old value in the worker that keeps it: the vault update that stopped using it is not known to be durable"
                        );
                        return;
                    }
                }
                // A backend that handed out a reference already in use broke
                // the contract, and the item behind it is another record's.
                None => {
                    let mut state = state.lock().await;
                    if !state.vault().is_ok_and(|vault| !in_use(vault, &remote)) {
                        tracing::warn!(
                            name,
                            worker = remote.worker,
                            code = codes::BACKEND_ERROR,
                            "left an item a write did not use in the worker that keeps it: a record may point at it"
                        );
                        return;
                    }
                }
            }
            Values::delete(&name, &remote, remotes).await;
        });
        #[cfg(test)]
        self.drops.lock().unwrap().push(task);
        #[cfg(not(test))]
        drop(task);
    }

    /// Commit `write` (see [`commit_write`]), release the vault lock, then
    /// drop in the background the item the commit left unused.
    fn finish_write(
        &self,
        mut guard: MutexGuard<'_, State>,
        write: Write<'_>,
        placed: Placed,
    ) -> Result<(SecretMeta, ChangedEvent), SecretsError> {
        let mut to_drop = None;
        let result = commit_write(&mut guard, &self.env_key, write, placed, &mut to_drop);
        let configured = guard.backend.clone();
        drop(guard);
        self.drop_in_background(configured, to_drop);
        result
    }

    /// Release the vault lock, and drop in the background the item `remote`
    /// written for `name`, which no saved record points at.
    fn abandon(&self, guard: MutexGuard<'_, State>, name: &str, remote: RemoteValue) {
        let configured = guard.backend.clone();
        drop(guard);
        self.drop_in_background(configured, Some(Orphan::unsaved(name, remote)));
    }

    /// Read the env store from `.env` only (tests).
    pub fn without_process_env(mut self) -> Self {
        self.process_env = false;
        self
    }

    fn env_source(&self, state: &State) -> EnvSource {
        EnvSource {
            dotenv: state.paths.dotenv.clone(),
            process_env: self.process_env,
        }
    }

    /// Load (or create) the vault now and take a first look at the shared
    /// variables; returns how many vault secrets it holds.
    pub async fn open(&self) -> Result<usize, SecretsError> {
        let mut guard = self.state.lock().await;
        let state = &mut *guard;
        let count = state.vault()?.secrets.len();
        self.scan_env(state);
        Ok(count)
    }

    pub async fn vault_path(&self) -> PathBuf {
        self.state.lock().await.paths.vault_path()
    }

    /// Point the store at new locations. The cached vault and key are
    /// dropped (the key is zeroized) and re-read on next use; call
    /// [`Store::env_changes`] after it to report what a new env file changed.
    pub async fn reconfigure(&self, paths: StorePaths) -> bool {
        let mut state = self.state.lock().await;
        let backend = state.backend.clone();
        self.repoint(&mut state, paths, backend)
    }

    /// Apply a configuration: the locations, as [`Store::reconfigure`], and
    /// the worker new vault secrets go to, together under the vault lock. A
    /// write that asked a worker meanwhile checks both again when it commits
    /// and starts over if either moved its value, so no write lands in one
    /// setting's vault with the other's worker. Returns whether the
    /// locations changed; a new `backend` applies either way.
    pub async fn apply_config(&self, paths: StorePaths, backend: Option<Target>) -> bool {
        let mut state = self.state.lock().await;
        self.note_budget(backend.as_ref());
        self.repoint(&mut state, paths, backend)
    }

    fn repoint(&self, state: &mut State, paths: StorePaths, backend: Option<Target>) -> bool {
        if state.paths == paths {
            state.backend = backend;
            return false;
        }
        // What the env store last saw carries over, so a new env file is
        // compared with the old one and the difference reported.
        let seen = std::mem::take(&mut state.env_seen);
        let worker_held = state.worker_held.clone();
        *state = State::new(paths, backend, worker_held);
        state.env_seen = seen;
        if let Err(error) = state.vault() {
            tracing::warn!(error = %error, "re-configured vault is not usable yet");
        }
        once::open(&state.paths.once_path());
        self.once_changed.notify_one();
        true
    }

    /// Create or rotate. `consumers`/`description` of `None` keep the current
    /// values (`[]`/none for a new secret). A value the vault keeps is sealed
    /// and committed under one vault lock; one a worker keeps is written
    /// without it, then applied to the record as it is by then: of two
    /// writes, the last to commit wins. A write whose vault, or the worker
    /// its value belongs with, changed meanwhile drops its item and starts
    /// over, at most [`ATTEMPTS`] times.
    pub async fn set(
        &self,
        name: &str,
        value: &SecretString,
        consumers: Option<Vec<String>>,
        description: Option<String>,
    ) -> Result<(SecretMeta, ChangedEvent), SecretsError> {
        self.set_checked(name, value, consumers, description, &|_| Ok(()))
            .await
    }

    /// [`Store::set`], refused when `check` refuses the record as it is
    /// under the vault lock (`None` when there is none): before a worker is
    /// asked, and again at the commit.
    pub async fn set_checked(
        &self,
        name: &str,
        value: &SecretString,
        consumers: Option<Vec<String>>,
        description: Option<String>,
        check: &RecordCheck<'_>,
    ) -> Result<(SecretMeta, ChangedEvent), SecretsError> {
        validate_name(name)?;
        validate_value(value)?;
        let consumers = consumers.map(normalize_consumers).transpose()?;
        let description = normalize_description(description)?;
        let write = Write {
            name,
            value,
            consumers,
            description,
            created_by: None,
            check: Some(check),
        };
        for _ in 0..ATTEMPTS {
            let mut guard = self.state.lock().await;
            check(guard.vault()?.secrets.get(name))?;
            let configured = guard.backend.clone();
            let current = guard.vault()?.secrets.get(name).cloned();
            check_new_name(name, current.is_some())?;
            let values = Values::at(current.as_ref(), self.remotes(&configured));
            if let Values::File = values {
                return self.finish_write(guard, write, Placed::Sealed);
            }
            // The key must be there before a worker is asked.
            guard.key(&self.env_key, true)?;
            let paths = guard.paths.clone();
            drop(guard);
            let remote = values.put_to_worker(name, value).await?;
            let mut guard = self.state.lock().await;
            match still_placed(&mut guard, &paths, name, &remote) {
                Ok(true) => return self.finish_write(guard, write, Placed::Kept(remote)),
                placed => {
                    self.abandon(guard, name, remote);
                    placed?;
                }
            }
        }
        Err(kept_changing())
    }

    /// Authorize, compare and commit. For a value the vault keeps, all of it
    /// under one vault lock. For one a worker keeps, the worker is asked
    /// without the lock, and the swap commits only if the record is still
    /// the one compared and the caller still allowed: of concurrent swaps,
    /// one wins. A swap whose vault, or the worker a new secret's value
    /// belongs with, changed meanwhile drops its item and starts over, at
    /// most [`ATTEMPTS`] times and within its budget. `started` is when the
    /// request came in, so whatever ran before this counts too.
    pub async fn compare_and_set(
        &self,
        name: &str,
        expected: Option<&SecretString>,
        value: &SecretString,
        consumers: Option<Vec<String>>,
        caller: Option<&str>,
        started: Instant,
    ) -> Result<Option<ChangedEvent>, SecretsError> {
        self.compare_and_set_checked(name, expected, value, consumers, caller, false, started)
            .await
    }

    /// [`Store::compare_and_set`]; with `sole_creator`, a new secret's
    /// consumers must be the caller alone, checked under the same lock.
    #[allow(clippy::too_many_arguments)]
    pub async fn compare_and_set_checked(
        &self,
        name: &str,
        expected: Option<&SecretString>,
        value: &SecretString,
        consumers: Option<Vec<String>>,
        caller: Option<&str>,
        sole_creator: bool,
        started: Instant,
    ) -> Result<Option<ChangedEvent>, SecretsError> {
        validate_name(name)?;
        validate_value(value)?;
        if let Some(expected) = expected {
            validate_value(expected)?;
        }
        let consumers = consumers.map(normalize_consumers).transpose()?;
        // With a worker, the waits for the lock, the read compared against
        // and the write share one budget, that worker's `timeout_ms` from
        // `started`, so the caller hears back within it. Until the record is
        // read, the configured worker's budget bounds the wait, or the
        // default one with none configured while the vault may hold a value
        // a worker keeps; an attempt that starts over keeps the deadline it
        // had.
        let budget = match self.budget_ms.load(Ordering::Relaxed) {
            0 if self.worker_held.load(Ordering::Relaxed) => DEFAULT_TIMEOUT_MS,
            budget => budget,
        };
        let mut deadline = (budget > 0).then(|| started + Duration::from_millis(budget));
        let mut kept: Option<Instant> = None;
        for _ in 0..ATTEMPTS {
            let mut guard = self.lock_by(deadline).await?;
            let configured = guard.backend.clone();
            let remotes = self.remotes(&configured);
            let current = guard.vault()?.secrets.get(name).cloned();
            check_new_name(name, current.is_some())?;
            let grants = swap_grants(current.as_ref(), consumers.as_deref());
            if !is_authorized(grants, caller) {
                return Err(forbidden(StoreKind::Vault, name, caller, grants.is_empty()));
            }
            if sole_creator && current.is_none() && grants.len() != 1 {
                return Err(SecretsError::new(
                    codes::SECRET_FORBIDDEN,
                    "a worker creates a secret with itself as its only consumer; naming others takes the manager token",
                ));
            }
            let expected = match (current.as_ref(), expected) {
                (None, None) => None,
                (Some(record), Some(expected)) => Some((record, expected)),
                _ => return Ok(None),
            };
            // An update cannot use this API to change the existing read allowlist.
            let write = Write {
                name,
                value,
                consumers: current.is_none().then(|| consumers.clone()).flatten(),
                description: None,
                created_by: (sole_creator && current.is_none())
                    .then_some(caller)
                    .flatten(),
                check: None,
            };
            let values = Values::at(current.as_ref(), remotes);
            if let Values::File = values {
                if let Some((record, expected)) = expected
                    && !values
                        .matches(&mut guard, &self.env_key, record, expected)
                        .await?
                {
                    return Ok(None);
                }
                return Ok(Some(self.finish_write(guard, write, Placed::Sealed)?.1));
            }
            deadline = values
                .deadline(started)
                .map(|own| kept.map_or(own, |kept| kept.min(own)));
            kept = deadline;
            // The key must be there before a worker is asked.
            guard.key(&self.env_key, true)?;
            let paths = guard.paths.clone();
            drop(guard);

            // Compare against the worker's value. A read that fails because
            // the record changed meanwhile is a swap lost, not an error.
            // Without a read to measure the worker, the write needs a guess.
            let mut at_least = values.unmeasured_write();
            if let Some((record, expected)) = expected {
                let read = Instant::now();
                let held = match values
                    .within(deadline, Duration::ZERO)?
                    .get_from_worker(record)
                    .await
                {
                    Ok(held) => held,
                    Err(error) => {
                        // Out of time for the lock: the read's error stands.
                        let Ok(mut guard) = self.lock_by(deadline).await else {
                            return Err(error);
                        };
                        // A reload meanwhile proves nothing about the
                        // record read, so the read's error stands.
                        if guard.paths == paths
                            && let Ok(vault) = guard.vault()
                            && item_of(vault.secrets.get(name)) != item_of(current.as_ref())
                        {
                            return Ok(None);
                        }
                        return Err(error);
                    }
                };
                if held.expose() != expected.expose() {
                    return Ok(None);
                }
                // The write needs about as long as the read took, and at most
                // what the shortest `timeout_ms` allows: a write the backend
                // may still finish after `secrets` stops waiting would only
                // leave an item nothing points at.
                at_least = read.elapsed().min(Duration::from_millis(MIN_TIMEOUT_MS));
            }
            let remote = values
                .within(deadline, at_least)?
                .put_to_worker(name, value)
                .await?;

            // Commit only if the record is still the one compared, in the
            // vault it was read from, and still with that worker.
            let mut guard = match self.lock_by(deadline).await {
                Ok(guard) => guard,
                Err(error) => {
                    self.drop_in_background(configured, Some(Orphan::unsaved(name, remote)));
                    return Err(error);
                }
            };
            if guard.paths == paths {
                let lost = match guard.vault() {
                    Ok(vault) => {
                        let now = vault.secrets.get(name);
                        item_of(now) != item_of(current.as_ref())
                            || !is_authorized(swap_grants(now, write.consumers.as_deref()), caller)
                    }
                    Err(error) => {
                        self.abandon(guard, name, remote);
                        return Err(error);
                    }
                };
                if lost {
                    self.abandon(guard, name, remote);
                    return Ok(None);
                }
                match still_placed(&mut guard, &paths, name, &remote) {
                    Ok(true) => {
                        return Ok(Some(
                            self.finish_write(guard, write, Placed::Kept(remote))?.1,
                        ));
                    }
                    Ok(false) => {}
                    Err(error) => {
                        self.abandon(guard, name, remote);
                        return Err(error);
                    }
                }
            }
            self.abandon(guard, name, remote);
        }
        Err(kept_changing())
    }

    /// Replace the allowlist.
    pub async fn access(
        &self,
        name: &str,
        consumers: Vec<String>,
    ) -> Result<(SecretMeta, ChangedEvent), SecretsError> {
        self.access_checked(name, consumers, |_| Ok(())).await
    }

    /// [`Store::access`], refused when `check` refuses the record as it is
    /// under the vault lock.
    pub async fn access_checked(
        &self,
        name: &str,
        consumers: Vec<String>,
        check: impl FnOnce(Option<&SecretRecord>) -> Result<(), SecretsError>,
    ) -> Result<(SecretMeta, ChangedEvent), SecretsError> {
        validate_name(name)?;
        let consumers = normalize_consumers(consumers)?;
        let mut guard = self.state.lock().await;
        let state = &mut *guard;
        let mut next = state.vault()?.clone();
        check_new_name(name, next.secrets.contains_key(name))?;
        let record = next
            .secrets
            .get_mut(name)
            .ok_or_else(|| SecretsError::not_found(name))?;
        check(Some(record))?;
        let at = now();
        record.consumers = consumers;
        record.updated_at = at.clone();
        let meta = record.meta();
        state.commit(next)?;
        let event = ChangedEvent::new(
            name,
            ChangeAction::AccessChanged,
            meta.fingerprint.clone(),
            &at,
        );
        Ok((meta, event))
    }

    /// `None` when there was nothing to delete.
    pub async fn delete(&self, name: &str) -> Result<Option<ChangedEvent>, SecretsError> {
        self.delete_checked(name, |_| Ok(())).await
    }

    /// [`Store::delete`], refused when `check` refuses the record as it is
    /// under the vault lock (`None` when there is none).
    pub async fn delete_checked(
        &self,
        name: &str,
        check: impl FnOnce(Option<&SecretRecord>) -> Result<(), SecretsError>,
    ) -> Result<Option<ChangedEvent>, SecretsError> {
        validate_name(name)?;
        let mut guard = self.state.lock().await;
        let state = &mut *guard;
        check(state.vault()?.secrets.get(name))?;
        if !state.vault()?.secrets.contains_key(name) {
            return Ok(None);
        }
        let mut next = state.vault()?.clone();
        let Some(record) = next.secrets.remove(name) else {
            return Ok(None);
        };
        state.commit(next)?;
        let deleted = ChangedEvent::new(name, ChangeAction::Deleted, None, &now());
        let configured = state.backend.clone();
        let orphan = record.backend.map(|remote| Orphan {
            name: name.to_owned(),
            remote,
            committed_in: Some(state.paths.data_dir.clone()),
        });
        drop(guard);
        self.drop_in_background(configured, orphan);
        Ok(Some(deleted))
    }

    pub async fn get(&self, name: &str) -> Result<Option<SecretMeta>, SecretsError> {
        validate_name(name)?;
        let mut state = self.state.lock().await;
        Ok(state.vault()?.secrets.get(name).map(SecretRecord::meta))
    }

    /// Authorize and read under one lock so a reload cannot switch the
    /// backend or the index between them. Never create a missing index here.
    pub(crate) async fn backend_references(
        &self,
        caller: Option<&str>,
    ) -> Result<Vec<String>, SecretsError> {
        let state = self.state.lock().await;
        let Some(worker) = caller.filter(|name| {
            state
                .backend
                .as_ref()
                .is_some_and(|target| target.worker == *name)
        }) else {
            return Err(SecretsError::new(
                codes::SECRET_FORBIDDEN,
                "only the configured backend may list its references",
            ));
        };
        // The backend is told what to fix. Paths and secret names go only to
        // this worker's log. An index still in memory may be the only good
        // copy, so then the message says what would lose it.
        let in_memory = state.vault.is_some();
        let disk = Vault::load(&state.paths.vault_path())
            .map_err(|error| {
                tracing::warn!(error = %error, "could not list the backend's references");
                SecretsError::vault(if in_memory {
                    "vault.json could not be loaded, but the index is still in memory: copy the file now, then find out which is current. A restart drops the index in memory, and the next change or resolve replaces the file. The secrets worker's log has the cause"
                } else {
                    "vault.json could not be loaded: repair or restore it. The secrets worker's log has the cause"
                })
            })?
            .ok_or_else(|| {
                SecretsError::vault(if in_memory {
                    "vault.json is missing, but the index is still in memory: if its volume is not mounted, mount it and copy any vault.json on it. Do not restart the secrets worker until a change or resolve has then written the file from memory, since a restart drops the index in memory"
                } else {
                    "vault.json is missing: restore it or mount its volume before the secrets worker loads the vault again, for example at a restart, or it creates an empty one"
                })
            })?;
        let is_complete = |record: &SecretRecord| match &record.backend {
            Some(remote) => !remote.reference.trim().is_empty() && !remote.worker.trim().is_empty(),
            None => !record.nonce.is_empty() && !record.ciphertext.is_empty(),
        };
        // A stale or incomplete file must not make a live item look unused.
        // A value lost from the file but not from memory is a difference
        // too: a restart could lose the only good copy.
        if let Some(live) = &state.vault
            && (live.vault_id != disk.vault_id
                || live.secrets.len() != disk.secrets.len()
                || live.secrets.iter().any(|(name, record)| {
                    disk.secrets.get(name).is_none_or(|other| {
                        other.backend != record.backend
                            || (is_complete(record) && !is_complete(other))
                    })
                }))
        {
            return Err(SecretsError::vault(
                "vault.json differs from the index in memory: copy the file now, then find out which is current. A restart drops the index in memory, and the next change or resolve replaces the file",
            ));
        }
        let incomplete = |name: &str| {
            tracing::warn!(name, "this secret's record in vault.json is incomplete");
            SecretsError::vault(
                "vault.json has an incomplete record: stop the secrets worker, repair or restore the file, then start it. The worker's log names the secret",
            )
        };
        let mut references = Vec::new();
        for (name, record) in disk.secrets {
            if !is_complete(&record) {
                return Err(incomplete(&name));
            }
            if let Some(remote) = record.backend
                && remote.worker == worker
            {
                references.push(remote.reference);
            }
        }
        // Do not disclose the alphabetical order of the secret names.
        references.sort_unstable();
        Ok(references)
    }

    pub async fn list(&self) -> Result<Vec<SecretMeta>, SecretsError> {
        let mut state = self.state.lock().await;
        Ok(state
            .vault()?
            .secrets
            .values()
            .map(SecretRecord::meta)
            .collect())
    }

    /// The allowlist of a stored secret, `None` when it is not stored.
    pub async fn consumers_of(&self, name: &str) -> Result<Option<Vec<String>>, SecretsError> {
        let mut state = self.state.lock().await;
        Ok(state
            .vault()?
            .secrets
            .get(name)
            .map(|record| record.consumers.clone()))
    }

    /// Decrypt for `caller` (a worker name, `None` when unidentified) if the
    /// allowlist admits it, then record the resolution. The record is
    /// re-checked under the lock, so an allowlist change that lands first wins.
    pub async fn resolve(
        &self,
        name: &str,
        caller: Option<&str>,
    ) -> Result<SecretString, SecretsError> {
        let mut guard = self.state.lock().await;
        let mut configured = guard.backend.clone();
        let record = {
            let state = &mut *guard;
            let record = authorized_record(state, name, caller)?;
            if record.backend.is_none() {
                let value = Values::of(&record, self.remotes(&configured))
                    .get(state, &self.env_key, &record)
                    .await?;
                note_resolution(state, name, caller);
                return Ok(value);
            }
            record
        };
        drop(guard);
        // A worker is asked without the vault lock, so a slow worker delays
        // only the calls for its own secrets. Afterwards the record is
        // checked again: an allowlist change or a delete that landed meanwhile
        // wins, as it does for a value the vault keeps, and a failure caused
        // by a rotation or a delete meanwhile is answered for the record as it
        // is now (asked once more if it now points elsewhere).
        let mut record = record;
        let mut asked_again = false;
        loop {
            let result = Values::of(&record, self.remotes(&configured))
                .get_from_worker(&record)
                .await;
            let mut guard = self.state.lock().await;
            let state = &mut *guard;
            let current = authorized_record(state, name, caller)?;
            // The worker answered for the item the record pointed at when it
            // was asked; if the record points elsewhere now, that answer is
            // not this secret's.
            if current.backend == record.backend {
                let value = result?;
                note_resolution(state, name, caller);
                return Ok(value);
            }
            if current.backend.is_none() {
                // Deleted and created again in the vault meanwhile.
                let value = Values::of(&current, self.remotes(&configured))
                    .get(state, &self.env_key, &current)
                    .await?;
                note_resolution(state, name, caller);
                return Ok(value);
            }
            if asked_again {
                return Err(SecretsError::new(
                    codes::SECRET_BACKEND_UNAVAILABLE,
                    "this secret changed while its worker was asked for it; try again",
                ));
            }
            asked_again = true;
            // Asked with the setting read under the lock that chose the
            // record, as a fresh resolve of it would be.
            configured = state.backend.clone();
            record = current;
        }
    }

    /// Combine detected values with what is stored: masked hints, and
    /// whether each detected value equals the stored one (fingerprint).
    pub async fn compare(
        &self,
        names: &[String],
        found: &[Found],
    ) -> Result<DetectResponse, SecretsError> {
        let mut guard = self.state.lock().await;
        let state = &mut *guard;
        let stored: HashMap<String, (String, String)> = state
            .vault()?
            .secrets
            .iter()
            .filter(|(name, _)| names.contains(name))
            .map(|(name, record)| {
                (
                    name.clone(),
                    (record.hint.clone(), record.fingerprint.clone()),
                )
            })
            .collect();
        let key = if found.iter().any(|item| stored.contains_key(&item.name)) {
            match state.key(&self.env_key, false) {
                Ok(key) => Some(key.clone()),
                Err(error) => {
                    tracing::warn!(
                        code = error.code,
                        "cannot compare detected values with stored ones"
                    );
                    None
                }
            }
        } else {
            None
        };
        let results = names
            .iter()
            .map(|name| {
                let stored_entry = stored.get(name);
                let sources = found
                    .iter()
                    .filter(|item| &item.name == name)
                    .map(|item| DetectedSource {
                        kind: item.kind,
                        location: item.location.clone(),
                        hint: mask(item.value.expose()),
                        matches_stored: match (stored_entry, &key) {
                            (Some((_, fingerprint)), Some(key)) => {
                                &key.fingerprint(item.value.expose().as_bytes()) == fingerprint
                            }
                            _ => false,
                        },
                    })
                    .collect();
                DetectResult {
                    name: name.clone(),
                    stored: stored_entry.is_some(),
                    stored_hint: stored_entry.map(|(hint, _)| hint.clone()),
                    sources,
                }
            })
            .collect();
        Ok(DetectResponse { results })
    }

    pub async fn status(&self, manager: ManagerInfo) -> Result<StatusResponse, SecretsError> {
        let mut guard = self.state.lock().await;
        let state = &mut *guard;
        let (vault_id, count, version) = {
            let vault = state.vault()?;
            (vault.vault_id.clone(), vault.secrets.len(), vault.version)
        };
        let (key_source, key_path) = if self.env_key.is_set() {
            (KeySourceKind::Env, None)
        } else {
            (KeySourceKind::File, state.paths.key_path(&vault_id))
        };
        let env_count = state.vault()?.env.len();
        let key = self.key_health(state)?;
        Ok(StatusResponse {
            vault_path: state.paths.vault_path().display().to_string(),
            key_source,
            key_path: key_path.map(|path| path.display().to_string()),
            count,
            version,
            env_file: state
                .paths
                .dotenv
                .as_ref()
                .map(|path| path.display().to_string()),
            env_count,
            key,
            manager,
        })
    }

    /// Whether the master key loads and matches the vault, without creating
    /// a key file or pinning the key in the vault header: `secrets::status`
    /// answers whatever state the key is in.
    fn key_health(&self, state: &mut State) -> Result<KeyHealth, SecretsError> {
        let (vault_id, key_check, sealed) = {
            let vault = state.vault()?;
            (
                vault.vault_id.clone(),
                vault.key_check.clone(),
                !vault.secrets.is_empty(),
            )
        };
        let sealed = sealed || state.once_waits();
        let file = state.paths.key_path(&vault_id);
        let outcome = if state.key.is_some() {
            Ok(())
        } else {
            keys::load_master_key(KeyRequest {
                env: &self.env_key,
                file: file.as_deref(),
                key_check: key_check.as_deref(),
                create: false,
                sealed,
                project_dir: state.paths.project_dir.as_deref(),
                tighten: false,
            })
            .and_then(|loaded| {
                // Without a check in the header, a stored value tells whether
                // the key is the vault's, in memory: nothing is written.
                if key_check.is_none() && !state.vault()?.opens_with(&loaded.key) {
                    return Err(SecretsError::new(
                        codes::KEY_MISMATCH,
                        "the master key does not open the values stored in this vault",
                    ));
                }
                Ok(())
            })
        };
        let reason = outcome.err().map(|error| error.key_reason());
        let key_file = if self.env_key.is_set() {
            None
        } else {
            file.map(|path| path.display().to_string())
        };
        Ok(KeyHealth {
            ok: reason.is_none(),
            reason: reason.flatten(),
            key_file,
            env_var: keys::KEY_ENV.to_owned(),
            fix: reason.flatten().and_then(|reason| {
                // A new key file cannot open values already stored, checked
                // or not.
                keys::fix_for(
                    reason,
                    key_check.is_some() || sealed,
                    keys::key_file_path(None, state.paths.key_dir.as_deref(), &vault_id).as_deref(),
                    state.paths.project_dir.as_deref(),
                )
            }),
        })
    }

    /// Share an environment variable: write `value` to `.env` when one is
    /// given, then create or update its grant. `consumers`/`description` of
    /// `None` keep the current values (`[]`/none for a new grant). A
    /// variable may be shared before it is set.
    pub async fn set_env(
        &self,
        name: &str,
        value: Option<&SecretString>,
        consumers: Option<Vec<String>>,
        description: Option<String>,
    ) -> Result<(SecretMeta, ChangedEvent), SecretsError> {
        validate_name(name)?;
        if let Some(value) = value {
            validate_value(value)?;
        }
        let consumers = consumers.map(normalize_consumers).transpose()?;
        let description = normalize_description(description)?;
        let mut guard = self.state.lock().await;
        let state = &mut *guard;
        let source = self.env_source(state);
        let before = source.read_one(name).map(|found| digest(&found.value));
        let mut next = state.vault()?.clone();
        check_new_name(name, next.env.contains_key(name))?;
        if let Some(value) = value {
            source.write(name, value)?;
        }
        let current = source.read_one(name);
        let seen = current.as_ref().map(|found| digest(&found.value));
        let at = now();
        let created = !next.env.contains_key(name);
        let grant = next.env.entry(name.to_owned()).or_insert_with(|| EnvGrant {
            name: name.to_owned(),
            description: None,
            consumers: Vec::new(),
            created_at: at.clone(),
            updated_at: at.clone(),
            last_resolved_at: None,
            last_resolved_by: None,
            handed_out: Vec::new(),
        });
        if let Some(consumers) = consumers {
            grant.consumers = consumers;
        }
        if let Some(description) = description {
            grant.description = description;
        }
        grant.updated_at = at.clone();
        let meta = grant.meta(current.as_ref());
        state.commit(next)?;
        // The watcher must not report this write again.
        state.env_seen.insert(name.to_owned(), seen);
        // As the watcher reports it: a variable that appears is created.
        let action = if created || (before.is_none() && seen.is_some()) {
            ChangeAction::Created
        } else if before != seen {
            ChangeAction::Rotated
        } else {
            ChangeAction::AccessChanged
        };
        Ok((meta, ChangedEvent::env(name, action, &at)))
    }

    /// Stop sharing a variable. Its value stays in `.env`. `None` when it
    /// was not shared.
    pub async fn delete_env(&self, name: &str) -> Result<Option<ChangedEvent>, SecretsError> {
        validate_name(name)?;
        let mut guard = self.state.lock().await;
        let state = &mut *guard;
        if !state.vault()?.env.contains_key(name) {
            return Ok(None);
        }
        let mut next = state.vault()?.clone();
        next.env.remove(name);
        state.commit(next)?;
        state.env_seen.remove(name);
        Ok(Some(ChangedEvent::env(name, ChangeAction::Deleted, &now())))
    }

    pub async fn get_env(&self, name: &str) -> Result<Option<SecretMeta>, SecretsError> {
        validate_name(name)?;
        let mut guard = self.state.lock().await;
        let state = &mut *guard;
        let source = self.env_source(state);
        Ok(state
            .vault()?
            .env
            .get(name)
            .map(|grant| grant.meta(source.read_one(name).as_ref())))
    }

    /// Every vault secret, then every shared variable with its current hint.
    pub async fn list_all(&self) -> Result<Vec<SecretMeta>, SecretsError> {
        let mut guard = self.state.lock().await;
        let state = &mut *guard;
        let source = self.env_source(state);
        let vault = state.vault()?;
        let names: Vec<String> = vault.env.keys().cloned().collect();
        let values = source.read(&names);
        Ok(vault
            .secrets
            .values()
            .map(SecretRecord::meta)
            .chain(
                vault
                    .env
                    .values()
                    .map(|grant| grant.meta(values.get(&grant.name))),
            )
            .collect())
    }

    /// The allowlist of a shared variable, `None` when it is not shared.
    pub async fn env_consumers_of(&self, name: &str) -> Result<Option<Vec<String>>, SecretsError> {
        let mut state = self.state.lock().await;
        Ok(state
            .vault()?
            .env
            .get(name)
            .map(|grant| grant.consumers.clone()))
    }

    /// The variable's current value for `caller` if its grant admits it,
    /// then record the resolution. Nothing about the value is revealed to a
    /// caller the grant does not admit.
    pub async fn resolve_env(
        &self,
        name: &str,
        caller: Option<&str>,
    ) -> Result<SecretString, SecretsError> {
        let mut guard = self.state.lock().await;
        let state = &mut *guard;
        let source = self.env_source(state);
        let grant = state.vault()?.env.get(name).ok_or_else(not_shared)?;
        if !is_authorized(&grant.consumers, caller) {
            return Err(forbidden(
                StoreKind::Env,
                name,
                caller,
                grant.consumers.is_empty(),
            ));
        }
        let value = source.read_one(name).ok_or_else(|| {
            SecretsError::new(
                codes::SECRET_NOT_FOUND,
                match source.dotenv_path() {
                    Some(path) => format!(
                        "environment variable `{name}` is not set in {} or in the secrets worker's environment",
                        path.display()
                    ),
                    None => format!(
                        "environment variable `{name}` is not set in the secrets worker's environment"
                    ),
                },
            )
        })?;
        let mut next = state.vault()?.clone();
        if let Some(grant) = next.env.get_mut(name) {
            grant.last_resolved_at = Some(now());
            grant.last_resolved_by = caller.map(str::to_owned);
        }
        if let Err(error) = state.commit(next) {
            tracing::warn!(error = %error, "could not record the resolution");
        }
        Ok(value.value)
    }

    /// Changes to shared variables since the last look, called when the
    /// operating system reports that `.env` changed: one event per variable
    /// set, changed or removed by an edit this worker did not make.
    pub async fn env_changes(&self) -> Vec<ChangedEvent> {
        let mut guard = self.state.lock().await;
        self.scan_env(&mut guard)
    }

    /// The `.env` the env store reads and writes.
    pub async fn dotenv_path(&self) -> Option<PathBuf> {
        self.state.lock().await.paths.dotenv.clone()
    }

    /// Compare every shared variable with what was last seen. A variable
    /// seen for the first time only sets the baseline.
    fn scan_env(&self, state: &mut State) -> Vec<ChangedEvent> {
        let names: Vec<String> = match state.vault() {
            Ok(vault) => vault.env.keys().cloned().collect(),
            Err(_) => return Vec::new(),
        };
        if names.is_empty() {
            return Vec::new();
        }
        let values = self.env_source(state).read(&names);
        let at = now();
        let mut events = Vec::new();
        for name in names {
            let seen = values.get(&name).map(|found| digest(&found.value));
            match state.env_seen.insert(name.clone(), seen) {
                Some(previous) if previous != seen => {
                    let action = match (previous, seen) {
                        (None, Some(_)) => ChangeAction::Created,
                        (Some(_), None) => ChangeAction::Deleted,
                        _ => ChangeAction::Rotated,
                    };
                    events.push(ChangedEvent::env(&name, action, &at));
                }
                _ => {}
            }
        }
        events
    }
}

/// A grant-less `env://` reference. The name is not echoed: a caller may have
/// put a raw credential after the scheme.
fn not_shared() -> SecretsError {
    SecretsError::new(
        codes::SECRET_FORBIDDEN,
        "that environment variable is not shared with any worker; allow one with secrets::access and store \"env\"",
    )
}

fn forbidden(
    store: StoreKind,
    name: &str,
    caller: Option<&str>,
    no_consumers: bool,
) -> SecretsError {
    let reference = names::reference_for(store, name);
    let message = match caller {
        _ if no_consumers => {
            format!("`{reference}` has no consumers yet; allow a worker with secrets::access")
        }
        Some(caller) => format!("worker `{caller}` is not a consumer of `{reference}`"),
        None => format!(
            "the calling worker could not be identified; only consumers of `{reference}` may resolve it"
        ),
    };
    SecretsError::new(codes::SECRET_FORBIDDEN, message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::KeyReason;
    use crate::detect::SourceKind;

    struct Fixture {
        _root: tempfile::TempDir,
        paths: StorePaths,
    }

    fn fixture() -> Fixture {
        let root = tempfile::tempdir().unwrap();
        let paths = StorePaths {
            data_dir: root.path().join("project/data/secrets"),
            key_file: None,
            key_dir: Some(root.path().join("home/.config/iii/secrets")),
            project_dir: Some(root.path().join("project")),
            dotenv: Some(root.path().join("project/.env")),
        };
        Fixture { _root: root, paths }
    }

    const VALUE: &str = "sk-ant-api03-abcdefghijklmnop-9f2c";

    const CONSUMER: &str = "provider-openai-codex";

    #[tokio::test]
    async fn compare_and_set_creates_rotates_and_preserves_consumers() {
        let fx = fixture();
        let store = Store::new(fx.paths.clone(), EnvKey::default());
        let first = SecretString::from(VALUE);
        let next = SecretString::from("rotated-synthetic-session");
        let grants = Some(vec![CONSUMER.into()]);
        let created = store
            .compare_and_set(
                "SESSION",
                None,
                &first,
                grants,
                Some(CONSUMER),
                Instant::now(),
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(created.action, ChangeAction::Created);
        let before = std::fs::read(fx.paths.vault_path()).unwrap();
        assert!(
            store
                .compare_and_set("SESSION", None, &next, None, Some(CONSUMER), Instant::now())
                .await
                .unwrap()
                .is_none()
        );
        assert_eq!(std::fs::read(fx.paths.vault_path()).unwrap(), before);
        let event = store
            .compare_and_set(
                "SESSION",
                Some(&first),
                &next,
                Some(vec!["intruder".into()]),
                Some(CONSUMER),
                Instant::now(),
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(event.action, ChangeAction::Rotated);
        assert_eq!(
            store.consumers_of("SESSION").await.unwrap().unwrap(),
            [CONSUMER]
        );
        let reopened = Store::new(fx.paths.clone(), EnvKey::default());
        assert_eq!(
            reopened
                .resolve("SESSION", Some(CONSUMER))
                .await
                .unwrap()
                .expose(),
            next.expose()
        );
        let disk = std::fs::read_to_string(fx.paths.vault_path()).unwrap();
        assert!(!disk.contains(VALUE));
        assert!(!disk.contains(next.expose()));
    }

    #[tokio::test]
    async fn compare_and_set_authorizes_before_comparison_and_rechecks_revocation() {
        let fx = fixture();
        let store = Store::new(fx.paths, EnvKey::default());
        let value = SecretString::from(VALUE);
        for caller in [None, Some("intruder")] {
            let error = store
                .compare_and_set(
                    "SESSION",
                    None,
                    &value,
                    Some(vec![CONSUMER.into()]),
                    caller,
                    Instant::now(),
                )
                .await
                .unwrap_err();
            assert_eq!(error.code, codes::SECRET_FORBIDDEN);
        }
        store
            .set("SESSION", &value, Some(vec![CONSUMER.into()]), None)
            .await
            .unwrap();
        for caller in [None, Some("intruder")] {
            assert_eq!(
                store
                    .compare_and_set("SESSION", None, &value, None, caller, Instant::now())
                    .await
                    .unwrap_err()
                    .code,
                codes::SECRET_FORBIDDEN
            );
        }
        store.access("SESSION", vec![]).await.unwrap();
        assert_eq!(
            store
                .compare_and_set(
                    "SESSION",
                    Some(&value),
                    &value,
                    None,
                    Some(CONSUMER),
                    Instant::now()
                )
                .await
                .unwrap_err()
                .code,
            codes::SECRET_FORBIDDEN
        );
    }

    #[tokio::test]
    async fn compare_and_set_has_one_concurrent_winner_and_validates_values() {
        let fx = fixture();
        let store = Store::new(fx.paths, EnvKey::default());
        let value = SecretString::from(VALUE);
        store
            .set("SESSION", &value, Some(vec![CONSUMER.into()]), None)
            .await
            .unwrap();
        let a = SecretString::from("candidate-a");
        let b = SecretString::from("candidate-b");
        let (a, b) = tokio::join!(
            store.compare_and_set(
                "SESSION",
                Some(&value),
                &a,
                None,
                Some(CONSUMER),
                Instant::now()
            ),
            store.compare_and_set(
                "SESSION",
                Some(&value),
                &b,
                None,
                Some(CONSUMER),
                Instant::now()
            ),
        );
        assert_eq!(
            usize::from(a.unwrap().is_some()) + usize::from(b.unwrap().is_some()),
            1
        );
        for invalid in [
            SecretString::from(""),
            SecretString::from("x".repeat(MAX_VALUE_BYTES + 1)),
        ] {
            assert_eq!(
                store
                    .compare_and_set(
                        "SESSION",
                        None,
                        &invalid,
                        None,
                        Some(CONSUMER),
                        Instant::now()
                    )
                    .await
                    .unwrap_err()
                    .code,
                codes::INVALID_REQUEST
            );
        }
    }

    #[tokio::test]
    async fn compare_and_set_failed_write_keeps_previous_value() {
        let fx = fixture();
        let store = Store::new(fx.paths.clone(), EnvKey::default());
        let value = SecretString::from(VALUE);
        store
            .set("SESSION", &value, Some(vec![CONSUMER.into()]), None)
            .await
            .unwrap();
        let path = fx.paths.vault_path();
        let previous = std::fs::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert!(
            store
                .compare_and_set(
                    "SESSION",
                    Some(&value),
                    &"replacement".into(),
                    None,
                    Some(CONSUMER),
                    Instant::now()
                )
                .await
                .is_err()
        );
        std::fs::remove_dir(&path).unwrap();
        std::fs::write(&path, previous).unwrap();
        assert_eq!(
            store
                .resolve("SESSION", Some(CONSUMER))
                .await
                .unwrap()
                .expose(),
            VALUE
        );
        assert_eq!(
            Store::new(fx.paths, EnvKey::default())
                .resolve("SESSION", Some(CONSUMER))
                .await
                .unwrap()
                .expose(),
            VALUE
        );
    }

    #[tokio::test]
    async fn set_list_resolve_round_trip_never_exposes_the_value() {
        let fx = fixture();
        let store = Store::new(fx.paths.clone(), EnvKey::default());
        let (meta, event) = store
            .set(
                "ANTHROPIC_API_KEY",
                &VALUE.into(),
                Some(vec!["llm-router".into()]),
                Some("Anthropic".into()),
            )
            .await
            .unwrap();
        assert_eq!(meta.reference, "secret://ANTHROPIC_API_KEY");
        assert_eq!(meta.hint, "sk-ant…9f2c");
        assert_eq!(meta.consumers, vec!["llm-router"]);
        assert_eq!(event.action, ChangeAction::Created);
        assert!(meta.fingerprint.is_some());
        assert_eq!(event.fingerprint, meta.fingerprint);

        let listed = serde_json::to_string(&store.list().await.unwrap()).unwrap();
        assert!(
            !listed.contains(VALUE) && !listed.contains("abcdefghijklmnop"),
            "{listed}"
        );
        let on_disk = std::fs::read_to_string(fx.paths.vault_path()).unwrap();
        assert!(!on_disk.contains("abcdefghijklmnop"), "{on_disk}");

        let value = store
            .resolve("ANTHROPIC_API_KEY", Some("llm-router"))
            .await
            .unwrap();
        assert_eq!(value.expose(), VALUE);
        let meta = store.get("ANTHROPIC_API_KEY").await.unwrap().unwrap();
        assert_eq!(meta.last_resolved_by.as_deref(), Some("llm-router"));
        assert!(meta.last_resolved_at.is_some());
    }

    #[tokio::test]
    async fn resolve_enforces_the_allowlist() {
        let fx = fixture();
        let store = Store::new(fx.paths.clone(), EnvKey::default());
        store.set("K", &VALUE.into(), None, None).await.unwrap();
        // Empty consumers: nobody.
        for caller in [Some("llm-router"), None] {
            let error = store.resolve("K", caller).await.unwrap_err();
            assert_eq!(error.code, codes::SECRET_FORBIDDEN);
            assert!(!error.message.contains("abcdefghijklmnop"));
        }
        store.access("K", vec!["llm-router".into()]).await.unwrap();
        assert!(store.resolve("K", Some("llm-router")).await.is_ok());
        assert_eq!(
            store.resolve("K", Some("harness")).await.unwrap_err().code,
            codes::SECRET_FORBIDDEN
        );
        assert_eq!(
            store
                .resolve("MISSING", Some("llm-router"))
                .await
                .unwrap_err()
                .code,
            codes::SECRET_NOT_FOUND
        );
        // Omitted consumers on rotation keep the list.
        let (meta, event) = store
            .set("K", &"sk-rotated-value-0000".into(), None, None)
            .await
            .unwrap();
        assert_eq!(meta.consumers, vec!["llm-router"]);
        assert_eq!(event.action, ChangeAction::Rotated);
        assert_eq!(
            store
                .resolve("K", Some("llm-router"))
                .await
                .unwrap()
                .expose(),
            "sk-rotated-value-0000"
        );
    }

    #[tokio::test]
    async fn rotation_changes_the_fingerprint_and_description_rules_hold() {
        let fx = fixture();
        let store = Store::new(fx.paths.clone(), EnvKey::default());
        let (first, _) = store
            .set("K", &"value-one-123456".into(), None, Some("first".into()))
            .await
            .unwrap();
        let (same, _) = store
            .set("K", &"value-one-123456".into(), None, None)
            .await
            .unwrap();
        assert_eq!(first.fingerprint, same.fingerprint);
        assert_eq!(same.description.as_deref(), Some("first"));
        let (rotated, _) = store
            .set("K", &"value-two-123456".into(), None, Some(" ".into()))
            .await
            .unwrap();
        assert_ne!(first.fingerprint, rotated.fingerprint);
        assert_eq!(rotated.description, None);
        assert_eq!(rotated.created_at, first.created_at);
    }

    #[tokio::test]
    async fn vault_persists_across_instances_with_private_permissions() {
        let fx = fixture();
        {
            let store = Store::new(fx.paths.clone(), EnvKey::default());
            store
                .set("A", &VALUE.into(), Some(vec!["llm-router".into()]), None)
                .await
                .unwrap();
            store
                .set("B", &"another-secret-xyz".into(), None, None)
                .await
                .unwrap();
            assert!(store.delete("B").await.unwrap().is_some());
            assert!(store.delete("B").await.unwrap().is_none());
        }
        let reopened = Store::new(fx.paths.clone(), EnvKey::default());
        assert_eq!(reopened.open().await.unwrap(), 1);
        assert_eq!(
            reopened
                .resolve("A", Some("llm-router"))
                .await
                .unwrap()
                .expose(),
            VALUE
        );
        let status = reopened
            .status(crate::manager::ManagerToken::default().info())
            .await
            .unwrap();
        assert_eq!(status.count, 1);
        assert_eq!(status.version, crate::vault::VAULT_VERSION);
        assert_eq!(status.key_source, KeySourceKind::File);
        let key_path = PathBuf::from(status.key_path.unwrap());
        assert!(key_path.starts_with(fx.paths.key_dir.as_ref().unwrap()));
        assert!(key_path.exists());
        #[cfg(unix)]
        {
            use crate::fsutil::{DIR_MODE, FILE_MODE, mode_of};
            assert_eq!(mode_of(&fx.paths.vault_path()).unwrap(), FILE_MODE);
            assert_eq!(mode_of(&fx.paths.data_dir).unwrap(), DIR_MODE);
            assert_eq!(mode_of(&key_path).unwrap(), FILE_MODE);
            assert_eq!(mode_of(key_path.parent().unwrap()).unwrap(), DIR_MODE);
        }
    }

    #[tokio::test]
    async fn status_reports_key_inside_project() {
        let fx = fixture();
        let mut paths = fx.paths.clone();
        let inside = fx
            .paths
            .project_dir
            .clone()
            .unwrap()
            .join(".iii/secrets.key");
        paths.key_file = Some(inside.clone());
        let store = Store::new(paths.clone(), EnvKey::default());
        let key = store
            .status(crate::manager::ManagerToken::default().info())
            .await
            .unwrap()
            .key;
        // The fix creates the vault's default key file, outside the project,
        // named literally.
        let outside = fx.paths.key_path(&vault_id(&fx)).unwrap();
        let (dir, file) = (
            outside.parent().unwrap().display().to_string(),
            outside.display().to_string(),
        );
        assert_eq!(
            serde_json::to_value(&key).unwrap(),
            serde_json::json!({
                "ok": false,
                "reason": "inside_project",
                "key_file": inside.display().to_string(),
                "env_var": "III_SECRETS_KEY",
                "fix": format!(
                    "(umask 077 && mkdir -p '{dir}' && set -C && openssl rand -base64 32 > '{file}' && chmod 600 '{file}') # then set the secrets worker's key_file to '{file}' and restart the engine"
                )
            })
        );
        // The same reason ends the error a write gets, and nothing was created.
        let error = store.set("A", &VALUE.into(), None, None).await.unwrap_err();
        assert_eq!(error.key_reason(), Some(KeyReason::InsideProject));
        assert!(!inside.exists());
        assert!(!outside.exists());

        // What the fix does, then `key_file` pointed at the file: the vault
        // works with it and keeps it owner-only.
        #[cfg(unix)]
        {
            let status = std::process::Command::new("sh")
                .arg("-c")
                .arg(key.fix.as_deref().unwrap())
                .status()
                .unwrap();
            assert!(status.success());
            assert_eq!(crate::fsutil::mode_of(&outside).unwrap(), 0o600);
            // Run twice, it refuses to replace the key it made.
            let again = std::process::Command::new("sh")
                .arg("-c")
                .arg(key.fix.as_deref().unwrap())
                .stderr(std::process::Stdio::null())
                .status()
                .unwrap();
            assert!(!again.success());
            let mut fixed = paths;
            fixed.key_file = Some(outside.clone());
            let store = Store::new(fixed, EnvKey::default());
            assert!(
                store
                    .status(crate::manager::ManagerToken::default().info())
                    .await
                    .unwrap()
                    .key
                    .ok
            );
            store.set("A", &VALUE.into(), None, None).await.unwrap();
        }

        // A home inside the project puts the default file there too: no path
        // outside it is known, so no fix.
        let mut paths = fx.paths.clone();
        paths.key_dir = Some(
            fx.paths
                .project_dir
                .clone()
                .unwrap()
                .join(".home/.config/iii/secrets"),
        );
        let key = Store::new(paths, EnvKey::default())
            .status(crate::manager::ManagerToken::default().info())
            .await
            .unwrap()
            .key;
        assert_eq!(key.reason, Some(KeyReason::InsideProject));
        assert_eq!(key.fix, None);
    }

    /// `secrets::status` changes nothing: a key file others can read stays
    /// as it is; the first real use narrows it.
    #[cfg(unix)]
    #[tokio::test]
    async fn status_never_chmods() {
        use std::os::unix::fs::PermissionsExt;
        let fx = fixture();
        let store = Store::new(fx.paths.clone(), EnvKey::default());
        store.set("A", &VALUE.into(), None, None).await.unwrap();
        let file = fx.paths.key_path(&vault_id(&fx)).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
        let fresh = Store::new(fx.paths.clone(), EnvKey::default());
        assert!(
            fresh
                .status(crate::manager::ManagerToken::default().info())
                .await
                .unwrap()
                .key
                .ok
        );
        assert_eq!(crate::fsutil::mode_of(&file).unwrap(), 0o644);
        fresh.set("B", &VALUE.into(), None, None).await.unwrap();
        assert_eq!(crate::fsutil::mode_of(&file).unwrap(), 0o600);
    }

    #[tokio::test]
    async fn status_answers_without_key() {
        // A vault that has never sealed anything: no key file yet, not a fault.
        let fx = fixture();
        let fresh = Store::new(fx.paths.clone(), EnvKey::default());
        let key = fresh
            .status(crate::manager::ManagerToken::default().info())
            .await
            .unwrap()
            .key;
        assert!(!key.ok);
        assert_eq!(key.reason, Some(KeyReason::NoMasterKey));
        assert_eq!(key.fix, None);
        let expected = fx.paths.key_path(&vault_id(&fx)).unwrap();
        assert_eq!(key.key_file, Some(expected.display().to_string()));
        assert!(!expected.exists(), "status never creates the key file");

        // Sealed under a key file that is then lost: missing, and no single
        // line brings it back.
        fresh
            .set("A", &VALUE.into(), Some(vec!["w".into()]), None)
            .await
            .unwrap();
        std::fs::remove_file(&expected).unwrap();
        let lost = Store::new(fx.paths.clone(), EnvKey::default());
        let status = lost
            .status(crate::manager::ManagerToken::default().info())
            .await
            .unwrap();
        assert_eq!(status.count, 1);
        assert!(!status.key.ok);
        assert_eq!(status.key.reason, Some(KeyReason::Missing));
        assert_eq!(status.key.fix, None);

        // A malformed key file.
        std::fs::write(&expected, "not-a-key\n").unwrap();
        let malformed = Store::new(fx.paths.clone(), EnvKey::default());
        let key = malformed
            .status(crate::manager::ManagerToken::default().info())
            .await
            .unwrap()
            .key;
        assert_eq!(key.reason, Some(KeyReason::Malformed));
        assert_eq!(key.fix, None);

        // Nowhere to keep a key file.
        let fx = fixture();
        let mut paths = fx.paths.clone();
        paths.key_dir = None;
        let homeless = Store::new(paths, EnvKey::default());
        let key = homeless
            .status(crate::manager::ManagerToken::default().info())
            .await
            .unwrap()
            .key;
        assert_eq!(key.reason, Some(KeyReason::NoLocation));
        assert_eq!(key.key_file, None);
        assert_eq!(key.fix, None);

        // Another key than the vault's: unusable, with no reason of the five.
        let fx = fixture();
        let sealer = MasterKey::generate().unwrap().to_base64().to_string();
        Store::new(fx.paths.clone(), EnvKey::from_value(Some(sealer)))
            .set("A", &VALUE.into(), None, None)
            .await
            .unwrap();
        let other = MasterKey::generate().unwrap().to_base64().to_string();
        let wrong = Store::new(fx.paths.clone(), EnvKey::from_value(Some(other)));
        let key = wrong
            .status(crate::manager::ManagerToken::default().info())
            .await
            .unwrap()
            .key;
        assert!(!key.ok);
        assert_eq!(key.reason, None);
        assert_eq!(key.fix, None);
    }

    #[tokio::test]
    async fn an_unchecked_vault_is_checked_against_a_stored_value() {
        // A vault with a value whose header records no key check, as one
        // written before it had one, or edited by hand.
        let fx = fixture();
        let right = MasterKey::generate().unwrap().to_base64().to_string();
        Store::new(fx.paths.clone(), EnvKey::from_value(Some(right.clone())))
            .set("A", &VALUE.into(), Some(vec!["w".into()]), None)
            .await
            .unwrap();
        let path = fx.paths.vault_path();
        let mut vault: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        vault.as_object_mut().unwrap().remove("key_check");
        std::fs::write(&path, serde_json::to_vec_pretty(&vault).unwrap()).unwrap();
        let before = std::fs::read(&path).unwrap();
        let unchanged = || assert_eq!(std::fs::read(&path).unwrap(), before);

        // The right key: ok, and status writes nothing.
        let store = Store::new(fx.paths.clone(), EnvKey::from_value(Some(right.clone())));
        assert!(
            store
                .status(crate::manager::ManagerToken::default().info())
                .await
                .unwrap()
                .key
                .ok
        );
        unchanged();

        // Another key: refused by status and by a resolve, and not pinned.
        let other = MasterKey::generate().unwrap().to_base64().to_string();
        let wrong = Store::new(fx.paths.clone(), EnvKey::from_value(Some(other)));
        let key = wrong
            .status(crate::manager::ManagerToken::default().info())
            .await
            .unwrap()
            .key;
        assert!(!key.ok);
        assert_eq!((key.reason, key.fix), (None, None));
        assert_eq!(
            wrong.resolve("A", Some("w")).await.unwrap_err().code,
            codes::KEY_MISMATCH
        );
        unchanged();

        // The right key still works, and is recorded on first use.
        let used = Store::new(fx.paths.clone(), EnvKey::from_value(Some(right)));
        assert_eq!(used.resolve("A", Some("w")).await.unwrap().expose(), VALUE);
        let raw: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert!(raw["key_check"].is_string());
    }

    #[tokio::test]
    async fn one_corrupt_record_does_not_make_the_right_key_look_wrong() {
        let fx = fixture();
        let right = MasterKey::generate().unwrap().to_base64().to_string();
        let store = Store::new(fx.paths.clone(), EnvKey::from_value(Some(right.clone())));
        for name in ["A", "B"] {
            store
                .set(name, &VALUE.into(), Some(vec!["w".into()]), None)
                .await
                .unwrap();
        }
        let path = fx.paths.vault_path();
        let mut vault: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        vault.as_object_mut().unwrap().remove("key_check");
        vault["secrets"]["A"]["nonce"] = serde_json::json!("AAAA");
        std::fs::write(&path, serde_json::to_vec_pretty(&vault).unwrap()).unwrap();
        let reopened = Store::new(fx.paths.clone(), EnvKey::from_value(Some(right.clone())));
        assert!(
            reopened
                .status(crate::manager::ManagerToken::default().info())
                .await
                .unwrap()
                .key
                .ok
        );
        assert_eq!(
            reopened.resolve("B", Some("w")).await.unwrap().expose(),
            VALUE
        );

        // Every record unreadable: no key can open them, so none is refused
        // for them; the vault opens, and only the corrupt records fail.
        vault["secrets"]["B"]["nonce"] = serde_json::json!("AAAA");
        std::fs::write(&path, serde_json::to_vec_pretty(&vault).unwrap()).unwrap();
        let unreadable = Store::new(fx.paths.clone(), EnvKey::from_value(Some(right)));
        assert!(
            unreadable
                .status(crate::manager::ManagerToken::default().info())
                .await
                .unwrap()
                .key
                .ok
        );
        assert_eq!(
            unreadable.resolve("B", Some("w")).await.unwrap_err().code,
            codes::VAULT_ERROR
        );
        unreadable
            .set("C", &VALUE.into(), Some(vec!["w".into()]), None)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn a_truncated_value_counts_as_unreadable_not_as_a_wrong_key() {
        let fx = fixture();
        let right = MasterKey::generate().unwrap().to_base64().to_string();
        let store = Store::new(fx.paths.clone(), EnvKey::from_value(Some(right.clone())));
        for name in ["A", "B"] {
            store
                .set(name, &VALUE.into(), Some(vec!["w".into()]), None)
                .await
                .unwrap();
        }
        let path = fx.paths.vault_path();
        let mut vault: serde_json::Value = serde_json::from_slice(&drop_key_check(&fx)).unwrap();
        let other = MasterKey::generate().unwrap().to_base64().to_string();
        let key_ok = |key: &str| {
            let store = Store::new(fx.paths.clone(), EnvKey::from_value(Some(key.to_owned())));
            async move {
                store
                    .status(crate::manager::ManagerToken::default().info())
                    .await
                    .unwrap()
                    .key
                    .ok
            }
        };

        // B's ciphertext too short to hold its tag: A still tells the keys apart.
        vault["secrets"]["B"]["ciphertext"] = serde_json::json!("");
        std::fs::write(&path, serde_json::to_vec_pretty(&vault).unwrap()).unwrap();
        assert!(key_ok(&right).await);
        assert!(!key_ok(&other).await);

        // A truncated too: nothing here opens with any key, so nothing refuses
        // one, rather than every key reading as the wrong one.
        vault["secrets"]["A"]["ciphertext"] = serde_json::json!("");
        std::fs::write(&path, serde_json::to_vec_pretty(&vault).unwrap()).unwrap();
        assert!(key_ok(&right).await);
        let reopened = Store::new(fx.paths.clone(), EnvKey::from_value(Some(right)));
        assert_ne!(
            reopened.resolve("A", Some("w")).await.unwrap_err().code,
            codes::KEY_MISMATCH
        );
    }

    /// Drop the header's key check from the vault at `fx`, as a vault written
    /// before it had one; the file's bytes afterwards.
    fn drop_key_check(fx: &Fixture) -> Vec<u8> {
        let path = fx.paths.vault_path();
        let mut vault: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        vault.as_object_mut().unwrap().remove("key_check");
        std::fs::write(&path, serde_json::to_vec_pretty(&vault).unwrap()).unwrap();
        std::fs::read(&path).unwrap()
    }

    #[tokio::test]
    async fn an_unchecked_vault_of_damaged_values_recovers_by_deleting_them() {
        let fx = fixture();
        let right = MasterKey::generate().unwrap().to_base64().to_string();
        Store::new(fx.paths.clone(), EnvKey::from_value(Some(right.clone())))
            .set("A", &VALUE.into(), Some(vec!["w".into()]), None)
            .await
            .unwrap();
        // One changed character: well formed, but no key authenticates it.
        let mut vault: serde_json::Value = serde_json::from_slice(&drop_key_check(&fx)).unwrap();
        let sealed = vault["secrets"]["A"]["ciphertext"].as_str().unwrap();
        let first = if sealed.starts_with('A') { "B" } else { "A" };
        let damaged = format!("{first}{}", &sealed[1..]);
        vault["secrets"]["A"]["ciphertext"] = serde_json::json!(damaged);
        std::fs::write(
            fx.paths.vault_path(),
            serde_json::to_vec_pretty(&vault).unwrap(),
        )
        .unwrap();

        // It cannot be told from a wrong key, so nothing is pinned or written.
        let store = Store::new(fx.paths.clone(), EnvKey::from_value(Some(right)));
        let refused = store.set("A", &VALUE.into(), None, None).await.unwrap_err();
        assert_eq!(refused.code, codes::KEY_MISMATCH);
        assert!(refused.message.contains("restore vault.json"), "{refused}");

        // Deleting takes no key, and then the same key is accepted.
        store.delete("A").await.unwrap().unwrap();
        store
            .set("A", &VALUE.into(), Some(vec!["w".into()]), None)
            .await
            .unwrap();
        store.resolve("A", Some("w")).await.unwrap();
    }

    #[tokio::test]
    async fn an_unchecked_vault_of_remote_references_opens() {
        let fx = fixture();
        let (store, stand_in) = stand_in_store(&fx).await;
        for name in ["A", "B"] {
            store
                .set(name, &VALUE.into(), Some(vec!["w".into()]), None)
                .await
                .unwrap();
        }
        let before = drop_key_check(&fx);

        // No value is sealed here, so none can check the key, and none can
        // be opened with a wrong one: the vault opens, status writes nothing.
        let reopened = Store::new(fx.paths.clone(), EnvKey::default()).with_caller(stand_in);
        reopened.set_backend(Some(keeper("vault-keeper"))).await;
        let key = reopened
            .status(crate::manager::ManagerToken::default().info())
            .await
            .unwrap()
            .key;
        assert!(key.ok, "{key:?}");
        assert_eq!(std::fs::read(fx.paths.vault_path()).unwrap(), before);
        // A write needs the key: it opens, and the key is recorded then.
        reopened
            .set("C", &VALUE.into(), Some(vec!["w".into()]), None)
            .await
            .unwrap();
        let raw: serde_json::Value =
            serde_json::from_slice(&std::fs::read(fx.paths.vault_path()).unwrap()).unwrap();
        assert!(raw["key_check"].is_string(), "{raw}");
    }

    #[tokio::test]
    async fn an_unchecked_mixed_vault_is_checked_against_its_sealed_values() {
        let fx = fixture();
        let (store, stand_in) = stand_in_store(&fx).await;
        store
            .set("REMOTE", &VALUE.into(), Some(vec!["w".into()]), None)
            .await
            .unwrap();
        store.set_backend(None).await;
        store
            .set("LOCAL", &VALUE.into(), Some(vec!["w".into()]), None)
            .await
            .unwrap();
        let before = drop_key_check(&fx);
        let path = fx.paths.vault_path();

        // The right key opens the sealed value.
        let right = Store::new(fx.paths.clone(), EnvKey::default()).with_caller(stand_in.clone());
        assert!(
            right
                .status(crate::manager::ManagerToken::default().info())
                .await
                .unwrap()
                .key
                .ok
        );
        assert_eq!(std::fs::read(&path).unwrap(), before);

        // Another key opens nothing sealed: refused, and not pinned.
        let other = MasterKey::generate().unwrap().to_base64().to_string();
        let wrong = Store::new(fx.paths.clone(), EnvKey::from_value(Some(other)))
            .with_caller(stand_in.clone());
        assert!(
            !wrong
                .status(crate::manager::ManagerToken::default().info())
                .await
                .unwrap()
                .key
                .ok
        );
        assert_eq!(
            wrong.resolve("LOCAL", Some("w")).await.unwrap_err().code,
            codes::KEY_MISMATCH
        );
        assert_eq!(std::fs::read(&path).unwrap(), before);

        // Its only sealed value unreadable: no key opens it, so it does not
        // hold the remote credential hostage. That one still rotates through
        // its worker; only the corrupt record fails.
        let mut vault: serde_json::Value = serde_json::from_slice(&before).unwrap();
        vault["secrets"]["LOCAL"]["nonce"] = serde_json::json!("AAAA");
        std::fs::write(&path, serde_json::to_vec_pretty(&vault).unwrap()).unwrap();
        let unreadable = Store::new(fx.paths.clone(), EnvKey::default()).with_caller(stand_in);
        assert!(
            unreadable
                .status(crate::manager::ManagerToken::default().info())
                .await
                .unwrap()
                .key
                .ok
        );
        unreadable
            .set("REMOTE", &"x-rotated-value-1".into(), None, None)
            .await
            .unwrap();
        assert_eq!(
            unreadable
                .resolve("REMOTE", Some("w"))
                .await
                .unwrap()
                .expose(),
            "x-rotated-value-1"
        );
        assert_eq!(
            unreadable
                .resolve("LOCAL", Some("w"))
                .await
                .unwrap_err()
                .code,
            codes::VAULT_ERROR
        );
    }

    #[tokio::test]
    async fn a_lost_key_of_an_unchecked_vault_is_missing_and_never_replaced() {
        let fx = fixture();
        let store = Store::new(fx.paths.clone(), EnvKey::default());
        store
            .set("A", &VALUE.into(), Some(vec!["w".into()]), None)
            .await
            .unwrap();
        let path = fx.paths.vault_path();
        let mut vault: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        vault.as_object_mut().unwrap().remove("key_check");
        std::fs::write(&path, serde_json::to_vec_pretty(&vault).unwrap()).unwrap();
        let before = std::fs::read(&path).unwrap();
        std::fs::remove_file(fx.paths.key_path(&vault_id(&fx)).unwrap()).unwrap();

        // Missing, not "nothing stored yet", in status and in errors alike,
        // and no line that would make a new key.
        let lost = Store::new(fx.paths.clone(), EnvKey::default());
        let key = lost
            .status(crate::manager::ManagerToken::default().info())
            .await
            .unwrap()
            .key;
        assert_eq!(key.reason, Some(KeyReason::Missing));
        assert_eq!(key.fix, None);
        assert_eq!(
            lost.resolve("A", Some("w")).await.unwrap_err().key_reason(),
            Some(KeyReason::Missing)
        );
        assert_eq!(std::fs::read(&path).unwrap(), before);

        // Pointed at a key file inside the project: still no new key.
        let mut paths = fx.paths.clone();
        paths.key_file = Some(
            fx.paths
                .project_dir
                .clone()
                .unwrap()
                .join(".iii/secrets.key"),
        );
        let key = Store::new(paths, EnvKey::default())
            .status(crate::manager::ManagerToken::default().info())
            .await
            .unwrap()
            .key;
        assert_eq!(key.reason, Some(KeyReason::InsideProject));
        assert_eq!(key.fix, None);
    }

    #[tokio::test]
    async fn status_key_ok_with_env() {
        let fx = fixture();
        let env_key = MasterKey::generate().unwrap().to_base64().to_string();
        let store = Store::new(fx.paths.clone(), EnvKey::from_value(Some(env_key)));
        let before = store
            .status(crate::manager::ManagerToken::default().info())
            .await
            .unwrap()
            .key;
        assert_eq!(
            serde_json::to_value(&before).unwrap(),
            serde_json::json!({"ok": true, "env_var": "III_SECRETS_KEY"})
        );
        store.set("A", &VALUE.into(), None, None).await.unwrap();
        assert!(
            store
                .status(crate::manager::ManagerToken::default().info())
                .await
                .unwrap()
                .key
                .ok
        );

        // A malformed III_SECRETS_KEY is reported as such, with no key file.
        let fx = fixture();
        let bad = Store::new(
            fx.paths.clone(),
            EnvKey::from_value(Some("dG9vIHNob3J0".into())),
        );
        let key = bad
            .status(crate::manager::ManagerToken::default().info())
            .await
            .unwrap()
            .key;
        assert_eq!(key.reason, Some(KeyReason::Malformed));
        assert_eq!(key.key_file, None);
    }

    fn vault_id(fx: &Fixture) -> String {
        crate::vault::Vault::load(&fx.paths.vault_path())
            .unwrap()
            .unwrap()
            .vault_id
    }

    #[tokio::test]
    async fn env_key_takes_precedence_and_a_lost_key_is_never_replaced() {
        let fx = fixture();
        let env_key = MasterKey::generate().unwrap().to_base64().to_string();
        let store = Store::new(fx.paths.clone(), EnvKey::from_value(Some(env_key.clone())));
        store
            .set("A", &VALUE.into(), Some(vec!["w".into()]), None)
            .await
            .unwrap();
        let status = store
            .status(crate::manager::ManagerToken::default().info())
            .await
            .unwrap();
        assert_eq!(status.key_source, KeySourceKind::Env);
        assert!(status.key_path.is_none());
        assert!(
            !fx.paths.key_dir.as_ref().unwrap().exists(),
            "env key never writes a key file"
        );

        // Without the env key there is no key file: refuse, do not regenerate.
        let without = Store::new(fx.paths.clone(), EnvKey::default());
        let error = without.resolve("A", Some("w")).await.unwrap_err();
        assert_eq!(error.code, codes::KEY_UNAVAILABLE);
        let error = without
            .set("B", &"x-value-123456".into(), None, None)
            .await
            .unwrap_err();
        assert_eq!(error.code, codes::KEY_UNAVAILABLE);
        // A different env key is a mismatch, not a decryption failure.
        let other = MasterKey::generate().unwrap().to_base64().to_string();
        let wrong = Store::new(fx.paths.clone(), EnvKey::from_value(Some(other)));
        assert_eq!(
            wrong.resolve("A", Some("w")).await.unwrap_err().code,
            codes::KEY_MISMATCH
        );
        let right = Store::new(fx.paths.clone(), EnvKey::from_value(Some(env_key)));
        assert_eq!(right.resolve("A", Some("w")).await.unwrap().expose(), VALUE);
    }

    #[tokio::test]
    async fn a_corrupt_vault_is_never_overwritten() {
        let fx = fixture();
        std::fs::create_dir_all(&fx.paths.data_dir).unwrap();
        std::fs::write(fx.paths.vault_path(), "{ not json").unwrap();
        let store = Store::new(fx.paths.clone(), EnvKey::default());
        assert_eq!(store.list().await.unwrap_err().code, codes::VAULT_ERROR);
        assert_eq!(
            store
                .set("A", &VALUE.into(), None, None)
                .await
                .unwrap_err()
                .code,
            codes::VAULT_ERROR
        );
        assert_eq!(
            std::fs::read_to_string(fx.paths.vault_path()).unwrap(),
            "{ not json"
        );
    }

    #[tokio::test]
    async fn invalid_input_is_rejected_without_echo() {
        let fx = fixture();
        let store = Store::new(fx.paths.clone(), EnvKey::default());
        for (name, value) in [
            ("bad name", "v-1234567890"),
            ("A", "   "),
            ("III_SECRETS_KEY", "abcdefgh12345"),
        ] {
            let error = store
                .set(name, &value.into(), None, None)
                .await
                .unwrap_err();
            assert_eq!(error.code, codes::INVALID_REQUEST);
            assert!(!error.message.contains("1234567890"));
        }
        let huge = "x".repeat(MAX_VALUE_BYTES + 1);
        assert!(
            store
                .set("A", &huge.as_str().into(), None, None)
                .await
                .is_err()
        );
        assert_eq!(
            store.access("MISSING", vec![]).await.unwrap_err().code,
            codes::SECRET_NOT_FOUND
        );
    }

    #[tokio::test]
    async fn compare_reports_matches_without_values() {
        let fx = fixture();
        let store = Store::new(fx.paths.clone(), EnvKey::default());
        store.set("A", &VALUE.into(), None, None).await.unwrap();
        let found = vec![
            Found {
                name: "A".into(),
                kind: SourceKind::Dotenv,
                location: "/p/.env".into(),
                value: VALUE.into(),
            },
            Found {
                name: "A".into(),
                kind: SourceKind::ProcessEnv,
                location: "env".into(),
                value: "sk-different-value-0000".into(),
            },
            Found {
                name: "B".into(),
                kind: SourceKind::LoginShell,
                location: "/bin/zsh".into(),
                value: "sk-b-value-1111".into(),
            },
        ];
        let names = vec!["A".to_owned(), "B".to_owned(), "C".to_owned()];
        let response = store.compare(&names, &found).await.unwrap();
        let json = serde_json::to_string(&response).unwrap();
        assert!(
            !json.contains("abcdefghijklmnop") && !json.contains("different-value"),
            "{json}"
        );
        let a = &response.results[0];
        assert!(a.stored);
        assert_eq!(a.stored_hint.as_deref(), Some("sk-ant…9f2c"));
        assert!(a.sources[0].matches_stored);
        assert!(!a.sources[1].matches_stored);
        let b = &response.results[1];
        assert!(!b.stored && b.stored_hint.is_none());
        assert_eq!(b.sources.len(), 1);
        assert!(!b.sources[0].matches_stored);
        assert!(response.results[2].sources.is_empty());
    }

    fn dotenv(fx: &Fixture) -> PathBuf {
        let path = fx.paths.dotenv.clone().unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        path
    }

    #[tokio::test]
    async fn env_store_shares_a_variable_and_reads_it_live() {
        let fx = fixture();
        let path = dotenv(&fx);
        std::fs::write(&path, format!("ANTHROPIC_API_KEY={VALUE}\n")).unwrap();
        let store = Store::new(fx.paths.clone(), EnvKey::default()).without_process_env();
        let (meta, event) = store
            .set_env(
                "ANTHROPIC_API_KEY",
                None,
                Some(vec!["llm-router".into()]),
                None,
            )
            .await
            .unwrap();
        assert_eq!(meta.reference, "env://ANTHROPIC_API_KEY");
        assert_eq!(meta.store, StoreKind::Env);
        assert_eq!(meta.hint, "sk-ant…9f2c");
        assert_eq!(meta.location.as_deref(), Some(path.to_str().unwrap()));
        assert!(meta.fingerprint.is_none());
        assert_eq!(event.reference, "env://ANTHROPIC_API_KEY");
        assert_eq!(event.action, ChangeAction::Created);

        let value = store
            .resolve_env("ANTHROPIC_API_KEY", Some("llm-router"))
            .await
            .unwrap();
        assert_eq!(value.expose(), VALUE);
        assert_eq!(
            store
                .resolve_env("ANTHROPIC_API_KEY", Some("harness"))
                .await
                .unwrap_err()
                .code,
            codes::SECRET_FORBIDDEN
        );
        // An edit to .env is what the next resolution returns.
        std::fs::write(&path, "ANTHROPIC_API_KEY=sk-ant-edited-by-hand-0000\n").unwrap();
        assert_eq!(
            store
                .resolve_env("ANTHROPIC_API_KEY", Some("llm-router"))
                .await
                .unwrap()
                .expose(),
            "sk-ant-edited-by-hand-0000"
        );
        let meta = store.get_env("ANTHROPIC_API_KEY").await.unwrap().unwrap();
        assert_eq!(meta.last_resolved_by.as_deref(), Some("llm-router"));

        // The vault keeps who may read it, never the value.
        let on_disk = std::fs::read_to_string(fx.paths.vault_path()).unwrap();
        assert!(on_disk.contains("\"env\""), "{on_disk}");
        assert!(!on_disk.contains("edited-by-hand") && !on_disk.contains("abcdefghij"));
        // Both stores list, each with its own reference.
        store.set("OTHER", &VALUE.into(), None, None).await.unwrap();
        let refs: Vec<String> = store
            .list_all()
            .await
            .unwrap()
            .into_iter()
            .map(|meta| meta.reference)
            .collect();
        assert_eq!(refs, vec!["secret://OTHER", "env://ANTHROPIC_API_KEY"]);
    }

    #[tokio::test]
    async fn env_store_writes_dotenv_and_reports_edits_made_elsewhere() {
        let fx = fixture();
        let path = dotenv(&fx);
        std::fs::write(&path, "# Provider keys\n# OPENAI_API_KEY=\nA=1\n").unwrap();
        let store = Store::new(fx.paths.clone(), EnvKey::default()).without_process_env();
        store.open().await.unwrap();
        let (meta, event) = store
            .set_env(
                "OPENAI_API_KEY",
                Some(&"sk-proj-first-0000".into()),
                Some(vec!["llm-router".into()]),
                None,
            )
            .await
            .unwrap();
        assert_eq!(event.action, ChangeAction::Created);
        assert_eq!(meta.hint, "sk-p…0000");
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "# Provider keys\nOPENAI_API_KEY=sk-proj-first-0000\nA=1\n"
        );
        // Its own write is not reported again.
        assert!(store.env_changes().await.is_empty());

        let (_, event) = store
            .set_env(
                "OPENAI_API_KEY",
                Some(&"sk-proj-second-1111".into()),
                None,
                None,
            )
            .await
            .unwrap();
        assert_eq!(event.action, ChangeAction::Rotated);
        let (meta, event) = store
            .set_env("OPENAI_API_KEY", None, Some(vec!["judge".into()]), None)
            .await
            .unwrap();
        assert_eq!(event.action, ChangeAction::AccessChanged);
        assert_eq!(meta.consumers, vec!["judge"]);

        let edit = |text: &str| std::fs::write(&path, text).unwrap();
        edit("OPENAI_API_KEY=sk-proj-by-hand-2222\n");
        let events = store.env_changes().await;
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].reference, "env://OPENAI_API_KEY");
        assert_eq!(events[0].action, ChangeAction::Rotated);
        assert!(store.env_changes().await.is_empty(), "unchanged file");
        edit("# removed\n");
        assert_eq!(store.env_changes().await[0].action, ChangeAction::Deleted);
        edit("OPENAI_API_KEY=sk-proj-is-back-3333\n");
        assert_eq!(store.env_changes().await[0].action, ChangeAction::Created);
    }

    #[tokio::test]
    async fn a_new_env_file_is_compared_with_the_old_one() {
        let fx = fixture();
        let path = dotenv(&fx);
        std::fs::write(
            &path,
            "A=same-value-0000\nB=dev-value-1111\nC=only-in-dev-2222\n",
        )
        .unwrap();
        let store = Store::new(fx.paths.clone(), EnvKey::default()).without_process_env();
        for name in ["A", "B", "C", "D"] {
            store
                .set_env(name, None, Some(vec!["w".into()]), None)
                .await
                .unwrap();
        }
        let staging = path.with_file_name(".env.staging");
        std::fs::write(
            &staging,
            "A=same-value-0000\nB=staging-value-3333\nD=only-in-staging\n",
        )
        .unwrap();
        assert!(
            store
                .reconfigure(StorePaths {
                    dotenv: Some(staging.clone()),
                    ..fx.paths.clone()
                })
                .await
        );
        let changes: Vec<(String, ChangeAction)> = store
            .env_changes()
            .await
            .into_iter()
            .map(|event| (event.name, event.action))
            .collect();
        assert_eq!(
            changes,
            vec![
                ("B".to_owned(), ChangeAction::Rotated),
                ("C".to_owned(), ChangeAction::Deleted),
                ("D".to_owned(), ChangeAction::Created),
            ]
        );
        assert_eq!(
            store.resolve_env("B", Some("w")).await.unwrap().expose(),
            "staging-value-3333"
        );
        // Writes go to the configured file, never the old one.
        store
            .set_env("E", Some(&"written-to-staging".into()), None, None)
            .await
            .unwrap();
        assert!(
            std::fs::read_to_string(&staging)
                .unwrap()
                .contains("E=written-to-staging")
        );
        assert!(!std::fs::read_to_string(&path).unwrap().contains("E="));
        assert_eq!(
            store
                .status(crate::manager::ManagerToken::default().info())
                .await
                .unwrap()
                .env_file
                .as_deref(),
            staging.to_str()
        );
    }

    #[tokio::test]
    async fn env_references_need_a_grant_and_a_value() {
        let fx = fixture();
        let path = dotenv(&fx);
        let store = Store::new(fx.paths.clone(), EnvKey::default()).without_process_env();
        // Not shared: refused without echoing the name.
        let error = store
            .resolve_env("sk-live-pasted", Some("w"))
            .await
            .unwrap_err();
        assert_eq!(error.code, codes::SECRET_FORBIDDEN);
        assert!(!error.message.contains("sk-live-pasted"), "{error}");
        // Shared with nobody yet.
        store.set_env("K", None, None, None).await.unwrap();
        assert_eq!(
            store.resolve_env("K", Some("w")).await.unwrap_err().code,
            codes::SECRET_FORBIDDEN
        );
        // Shared but unset.
        let (meta, _) = store
            .set_env("K", None, Some(vec!["w".into()]), None)
            .await
            .unwrap();
        assert_eq!(meta.hint, "");
        assert!(meta.location.is_none());
        let error = store.resolve_env("K", Some("w")).await.unwrap_err();
        assert_eq!(error.code, codes::SECRET_NOT_FOUND);
        assert!(error.message.contains(path.to_str().unwrap()), "{error}");
        // A value .env cannot hold is refused before anything is written.
        assert_eq!(
            store
                .set_env("K", Some(&"two\nlines-value".into()), None, None)
                .await
                .unwrap_err()
                .code,
            codes::INVALID_REQUEST
        );
        assert!(!path.exists());
        // Unsharing keeps the variable and restores the original vault layout.
        std::fs::write(&path, "K=still-here-value\n").unwrap();
        assert!(store.delete_env("K").await.unwrap().is_some());
        assert!(store.delete_env("K").await.unwrap().is_none());
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "K=still-here-value\n"
        );
        let on_disk = std::fs::read_to_string(fx.paths.vault_path()).unwrap();
        assert!(!on_disk.contains("\"env\""), "{on_disk}");
        assert_eq!(
            store
                .status(crate::manager::ManagerToken::default().info())
                .await
                .unwrap()
                .env_count,
            0
        );
    }

    #[tokio::test]
    async fn reconfigure_switches_vaults() {
        let first = fixture();
        let second = fixture();
        let store = Store::new(first.paths.clone(), EnvKey::default());
        store.set("A", &VALUE.into(), None, None).await.unwrap();
        assert!(!store.reconfigure(first.paths.clone()).await);
        assert!(store.reconfigure(second.paths.clone()).await);
        assert!(store.list().await.unwrap().is_empty());
        assert_eq!(store.vault_path().await, second.paths.vault_path());
    }

    fn keeper(worker: &str) -> Target {
        Target {
            worker: worker.into(),
            timeout_ms: 5_000,
        }
    }

    async fn stand_in_store(
        fx: &Fixture,
    ) -> (Store, std::sync::Arc<crate::backend::testing::StandIn>) {
        let stand_in = std::sync::Arc::new(crate::backend::testing::StandIn::default());
        let store = Store::new(fx.paths.clone(), EnvKey::default()).with_caller(stand_in.clone());
        store.set_backend(Some(keeper("vault-keeper"))).await;
        (store, stand_in)
    }

    /// Wait for every background drop started so far to finish.
    async fn drops_done(store: &Store) {
        let drops = std::mem::take(&mut *store.drops.lock().unwrap());
        for task in drops {
            task.await.unwrap();
        }
    }

    /// The reference `name`'s record points at.
    async fn reference_of(store: &Store, name: &str) -> String {
        store.state.lock().await.vault().unwrap().secrets[name]
            .backend
            .clone()
            .unwrap()
            .reference
    }

    /// Wait up to five seconds for `done`, failing with `what` after that.
    async fn eventually(what: &str, done: impl Fn() -> bool) {
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        while !done() {
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for {what}"
            );
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    }

    /// Wait for an item that a commit stopped pointing at to be dropped. It
    /// is dropped only once the vault's directory is synced, which only unix
    /// can do (`fsutil::sync_dir`); elsewhere the item stays, so `done`,
    /// which needs it gone, must not hold.
    async fn eventually_dropped(what: &str, done: impl Fn() -> bool) {
        #[cfg(unix)]
        eventually(what, done).await;
        #[cfg(not(unix))]
        {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            assert!(
                !done(),
                "{what}: dropped, though the vault cannot be synced"
            );
        }
    }

    /// Run `write` while a directory stands where vault.json is, so the
    /// vault cannot save, then put the file back.
    async fn with_unsaveable_vault<T>(
        fx: &Fixture,
        write: impl std::future::Future<Output = T>,
    ) -> T {
        let path = fx.paths.vault_path();
        let saved = std::fs::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        let result = write.await;
        std::fs::remove_dir(&path).unwrap();
        std::fs::write(&path, saved).unwrap();
        result
    }

    #[tokio::test]
    async fn only_the_configured_backend_gets_its_current_references() {
        let fx = fixture();
        let (store, _) = stand_in_store(&fx).await;
        let backend = Some("vault-keeper");
        store.set("A", &VALUE.into(), None, None).await.unwrap();
        let first = reference_of(&store, "A").await;
        assert_eq!(
            store.backend_references(backend).await.unwrap(),
            std::slice::from_ref(&first)
        );
        for caller in [
            None,
            Some("harness"),
            Some("iii-cli:call"),
            Some("vault-keeper-copy"),
        ] {
            assert_eq!(
                store.backend_references(caller).await.unwrap_err().code,
                codes::SECRET_FORBIDDEN
            );
        }
        store.set("A", &"rotated".into(), None, None).await.unwrap();
        let second = reference_of(&store, "A").await;
        assert_ne!(first, second);
        assert_eq!(store.backend_references(backend).await.unwrap(), [second]);
        store.set_backend(Some(keeper("other"))).await;
        assert!(
            store
                .backend_references(Some("other"))
                .await
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            store.backend_references(backend).await.unwrap_err().code,
            codes::SECRET_FORBIDDEN
        );
        store.set_backend(None).await;
        assert_eq!(
            store.backend_references(None).await.unwrap_err().code,
            codes::SECRET_FORBIDDEN
        );
    }

    #[tokio::test]
    async fn only_the_callers_references_are_listed_in_a_mixed_vault() {
        let fx = fixture();
        let (store, _) = stand_in_store(&fx).await;
        store.set_backend(None).await;
        store.set("Local", &VALUE.into(), None, None).await.unwrap();
        store.set_backend(Some(keeper("other"))).await;
        store.set("B", &VALUE.into(), None, None).await.unwrap();
        store.set_backend(Some(keeper("vault-keeper"))).await;
        store.set("C", &VALUE.into(), None, None).await.unwrap();
        store.set("A", &VALUE.into(), None, None).await.unwrap();
        let mut expected = [
            reference_of(&store, "C").await,
            reference_of(&store, "A").await,
        ];
        expected.sort_unstable();
        assert_eq!(
            store
                .backend_references(Some("vault-keeper"))
                .await
                .unwrap(),
            expected
        );
    }

    #[tokio::test]
    async fn an_unreadable_or_stale_index_never_answers_with_a_list() {
        const NAME: &str = "PRIVATE_NAME";
        const LOCAL: &str = "PRIVATE_LOCAL";
        const MISSING: &str = "vault.json is missing: ";
        const MISSING_IN_MEMORY: &str = "vault.json is missing, but the index is still in memory: ";
        const UNLOADED: &str = "vault.json could not be loaded: ";
        const UNLOADED_IN_MEMORY: &str =
            "vault.json could not be loaded, but the index is still in memory: ";
        const DIFFERS: &str = "vault.json differs from the index in memory: ";
        const INCOMPLETE: &str = "vault.json has an incomplete record: ";
        let fx = fixture();
        let log = fx._root.path().join("references.log");
        let writer = std::fs::File::options()
            .create(true)
            .append(true)
            .open(&log)
            .unwrap();
        let _logging = tracing::subscriber::set_default(
            tracing_subscriber::fmt()
                .with_ansi(false)
                .with_writer(writer)
                .finish(),
        );
        let (store, _) = stand_in_store(&fx).await;
        let path = fx.paths.vault_path();
        let refused = async |store: &Store, says: &str| {
            let error = store
                .backend_references(Some("vault-keeper"))
                .await
                .unwrap_err();
            assert_eq!(error.code, codes::VAULT_ERROR);
            assert!(error.message.starts_with(says), "{}", error.message);
            let directory = fx.paths.data_dir.to_str().unwrap();
            for private in ["PRIVATE", "stale", directory] {
                assert!(!error.message.contains(private), "{}", error.message);
            }
        };

        refused(&store, MISSING).await;
        let consumers = Some(vec![CONSUMER.into()]);
        store
            .set(NAME, &VALUE.into(), consumers, None)
            .await
            .unwrap();
        store.set_backend(None).await;
        store.set(LOCAL, &VALUE.into(), None, None).await.unwrap();
        store.set_backend(Some(keeper("vault-keeper"))).await;
        let saved = Vault::load(&path).unwrap().unwrap();
        let with_reference = |reference: &str| {
            let mut vault = saved.clone();
            let record = vault.secrets.get_mut(NAME).unwrap();
            record.backend.as_mut().unwrap().reference = reference.into();
            vault
        };
        with_reference("stale").save(&path).unwrap();
        refused(&store, DIFFERS).await;
        // A resolve is enough to replace the file, as the message warns.
        store.resolve(NAME, Some(CONSUMER)).await.unwrap();
        store
            .backend_references(Some("vault-keeper"))
            .await
            .unwrap();
        // The running worker still has the value this file lost.
        let mut no_ciphertext = saved.clone();
        no_ciphertext
            .secrets
            .get_mut(LOCAL)
            .unwrap()
            .ciphertext
            .clear();
        no_ciphertext.save(&path).unwrap();
        refused(&store, DIFFERS).await;
        let mut emptied = saved.clone();
        emptied.secrets.clear();
        emptied.save(&path).unwrap();
        refused(&store, DIFFERS).await;
        Vault::new().save(&path).unwrap();
        refused(&store, DIFFERS).await;

        // With the index in memory, a resolve writes the file again.
        std::fs::remove_file(&path).unwrap();
        refused(&store, MISSING_IN_MEMORY).await;
        store.resolve(NAME, Some(CONSUMER)).await.unwrap();
        store
            .backend_references(Some("vault-keeper"))
            .await
            .unwrap();
        std::fs::write(&path, b"{").unwrap();
        refused(&store, UNLOADED_IN_MEMORY).await;
        let (restarted, _) = stand_in_store(&fx).await;
        refused(&restarted, UNLOADED).await;
        // It replaces a file that cannot be loaded, too.
        store.resolve(NAME, Some(CONSUMER)).await.unwrap();
        store
            .backend_references(Some("vault-keeper"))
            .await
            .unwrap();
        // The log has the cause the backend is not told.
        let logged = || std::fs::read_to_string(&log).unwrap();
        assert!(logged().contains("is not valid"), "{}", logged());
        assert!(!logged().contains("PRIVATE"), "{}", logged());

        // A restarted worker loads an incomplete record as it is.
        let mut no_worker = saved.clone();
        let record = no_worker.secrets.get_mut(NAME).unwrap();
        record.backend.as_mut().unwrap().worker = " ".into();
        for (name, incomplete) in [
            (NAME, with_reference(" ")),
            (NAME, no_worker),
            (LOCAL, no_ciphertext),
        ] {
            incomplete.save(&path).unwrap();
            let (restarted, _) = stand_in_store(&fx).await;
            restarted.open().await.unwrap();
            std::fs::write(&log, b"").unwrap();
            refused(&restarted, INCOMPLETE).await;
            assert!(logged().contains(name), "{}", logged());
        }
    }

    #[tokio::test]
    async fn a_reload_applies_the_backend_with_the_paths() {
        let first = fixture();
        let second = fixture();
        let stand_in = std::sync::Arc::new(crate::backend::testing::StandIn::default());
        let store =
            Store::new(first.paths.clone(), EnvKey::default()).with_caller(stand_in.clone());
        // Only the backend changes: it applies all the same.
        assert!(
            !store
                .apply_config(first.paths.clone(), Some(keeper("vault-keeper")))
                .await
        );
        store.set("A", &VALUE.into(), None, None).await.unwrap();
        assert_eq!(stand_in.items.lock().unwrap().len(), 1);
        // Both change at once.
        assert!(store.apply_config(second.paths.clone(), None).await);
        store.set("B", &VALUE.into(), None, None).await.unwrap();
        assert_eq!(store.vault_path().await, second.paths.vault_path());
        let record = store.state.lock().await.vault().unwrap().secrets["B"].clone();
        assert!(record.backend.is_none() && !record.ciphertext.is_empty());
        assert_eq!(stand_in.items.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_worker_keeps_new_values_and_the_vault_keeps_the_record() {
        let fx = fixture();
        let (store, stand_in) = stand_in_store(&fx).await;
        let (meta, event) = store
            .set("A", &VALUE.into(), Some(vec!["llm-router".into()]), None)
            .await
            .unwrap();
        assert_eq!(event.action, ChangeAction::Created);
        assert_eq!(meta.backend.as_deref(), Some("vault-keeper"));
        assert_eq!(meta.hint, mask(VALUE));
        // The value is in the worker, not in vault.json.
        let file = std::fs::read_to_string(fx.paths.vault_path()).unwrap();
        assert!(!file.contains(VALUE));
        let record = store.state.lock().await.vault().unwrap().secrets["A"].clone();
        let remote = record.backend.clone().unwrap();
        assert_eq!(remote.worker, "vault-keeper");
        assert!(record.nonce.is_empty() && record.ciphertext.is_empty());
        assert_eq!(stand_in.value(&remote.reference).as_deref(), Some(VALUE));

        // Resolve reads it back; the allowlist is still enforced here.
        assert_eq!(
            store
                .resolve("A", Some("llm-router"))
                .await
                .unwrap()
                .expose(),
            VALUE
        );
        assert_eq!(
            store.resolve("A", Some("intruder")).await.unwrap_err().code,
            codes::SECRET_FORBIDDEN
        );

        // Rotation writes a new item, then drops the old one.
        let rotated = "sk-ant-api03-rotated-value-0000";
        store.set("A", &rotated.into(), None, None).await.unwrap();
        let second = reference_of(&store, "A").await;
        assert_ne!(second, remote.reference);
        assert_eq!(stand_in.value(&second).as_deref(), Some(rotated));
        eventually_dropped("the rotated-out item to be dropped", || {
            stand_in.value(&remote.reference).is_none()
        })
        .await;
        // Compare-and-set compares against the worker's value.
        assert!(
            store
                .compare_and_set(
                    "A",
                    Some(&VALUE.into()),
                    &"x-value-123456".into(),
                    None,
                    Some("llm-router"),
                    Instant::now()
                )
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            store
                .compare_and_set(
                    "A",
                    Some(&rotated.into()),
                    &VALUE.into(),
                    None,
                    Some("llm-router"),
                    Instant::now()
                )
                .await
                .unwrap()
                .is_some()
        );
        let third = reference_of(&store, "A").await;
        assert_eq!(stand_in.value(&third).as_deref(), Some(VALUE));
        eventually_dropped("the swapped-out item to be dropped", || {
            stand_in.value(&second).is_none()
        })
        .await;

        // Metadata never calls the worker.
        let before = stand_in.calls.lock().unwrap().len();
        store.list().await.unwrap();
        store.get("A").await.unwrap();
        assert_eq!(stand_in.calls.lock().unwrap().len(), before);

        // Delete drops the record, then the worker's item.
        store.delete("A").await.unwrap();
        assert!(store.get("A").await.unwrap().is_none());
        eventually_dropped("the deleted secret's item to be dropped", || {
            stand_in.items.lock().unwrap().is_empty()
        })
        .await;
    }

    #[tokio::test]
    async fn a_secret_stays_where_it_was_created() {
        let fx = fixture();
        let (store, stand_in) = stand_in_store(&fx).await;
        store
            .set("REMOTE", &VALUE.into(), Some(vec!["w".into()]), None)
            .await
            .unwrap();
        store.set_backend(None).await;
        store
            .set("LOCAL", &VALUE.into(), Some(vec!["w".into()]), None)
            .await
            .unwrap();
        let state = store.state.lock().await.vault().unwrap().clone();
        assert!(state.secrets["LOCAL"].backend.is_none());
        assert!(!state.secrets["LOCAL"].ciphertext.is_empty());
        assert!(state.secrets["REMOTE"].backend.is_some());
        // Still read from the worker after the setting went back to the vault.
        assert_eq!(
            store.resolve("REMOTE", Some("w")).await.unwrap().expose(),
            VALUE
        );
        assert_eq!(
            store.resolve("LOCAL", Some("w")).await.unwrap().expose(),
            VALUE
        );
        assert_eq!(stand_in.items.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_missing_worker_is_unavailable_and_the_vault_unchanged() {
        let fx = fixture();
        let (store, stand_in) = stand_in_store(&fx).await;
        store
            .set("A", &VALUE.into(), Some(vec!["w".into()]), None)
            .await
            .unwrap();
        *stand_in.missing.lock().unwrap() = true;
        assert_eq!(
            store.resolve("A", Some("w")).await.unwrap_err().code,
            codes::SECRET_BACKEND_UNAVAILABLE
        );
        let before = std::fs::read(fx.paths.vault_path()).unwrap();
        assert_eq!(
            store
                .set("B", &VALUE.into(), None, None)
                .await
                .unwrap_err()
                .code,
            codes::SECRET_BACKEND_UNAVAILABLE
        );
        assert!(store.get("B").await.unwrap().is_none());
        assert_eq!(std::fs::read(fx.paths.vault_path()).unwrap(), before);
        // Without an engine connection at all, the same answer.
        let detached = Store::new(fx.paths.clone(), EnvKey::default());
        assert_eq!(
            detached.resolve("A", Some("w")).await.unwrap_err().code,
            codes::SECRET_BACKEND_UNAVAILABLE
        );
    }

    fn vault_json(fx: &Fixture) -> serde_json::Value {
        serde_json::from_slice(&std::fs::read(fx.paths.vault_path()).unwrap()).unwrap()
    }

    #[tokio::test]
    async fn a_first_write_that_fails_pins_no_key() {
        let fx = fixture();
        let (store, stand_in) = stand_in_store(&fx).await;
        *stand_in.missing.lock().unwrap() = true;
        assert_eq!(
            store
                .set("A", &VALUE.into(), None, None)
                .await
                .unwrap_err()
                .code,
            codes::SECRET_BACKEND_UNAVAILABLE
        );
        let vault = vault_json(&fx);
        assert!(vault.get("key_check").is_none(), "{vault}");
        // Pinned with the first record the vault saves.
        *stand_in.missing.lock().unwrap() = false;
        store.set("A", &VALUE.into(), None, None).await.unwrap();
        assert!(vault_json(&fx)["key_check"].is_string());
    }

    #[tokio::test]
    async fn the_vault_is_version_2_only_while_a_worker_holds_a_value() {
        let fx = fixture();
        let (store, _stand_in) = stand_in_store(&fx).await;
        store.set_backend(None).await;
        store.set("LOCAL", &VALUE.into(), None, None).await.unwrap();
        assert_eq!(vault_json(&fx)["version"], 1);
        store.set_backend(Some(keeper("vault-keeper"))).await;
        store
            .set("REMOTE", &VALUE.into(), None, None)
            .await
            .unwrap();
        // A worker that reads only version 1 refuses it instead of dropping
        // the records' `backend` on its next write.
        assert_eq!(vault_json(&fx)["version"], 2);
        assert_eq!(
            Store::new(fx.paths.clone(), EnvKey::default())
                .open()
                .await
                .unwrap(),
            2
        );
        store.delete("REMOTE").await.unwrap();
        assert_eq!(vault_json(&fx)["version"], 1);
    }

    #[tokio::test]
    async fn a_rotation_writes_a_new_item_even_when_the_old_one_is_lost() {
        let fx = fixture();
        let (store, stand_in) = stand_in_store(&fx).await;
        store
            .set("A", &VALUE.into(), Some(vec!["w".into()]), None)
            .await
            .unwrap();
        let first = reference_of(&store, "A").await;
        // The worker lost the item: a rotation never needed it.
        stand_in.items.lock().unwrap().clear();
        store
            .set("A", &"x-rotated-value-1".into(), None, None)
            .await
            .unwrap();
        let second = reference_of(&store, "A").await;
        assert_ne!(first, second);
        assert_eq!(
            store.resolve("A", Some("w")).await.unwrap().expose(),
            "x-rotated-value-1"
        );
        // Asked to drop the lost one all the same.
        eventually_dropped("the lost item's drop", || {
            stand_in
                .calls
                .lock()
                .unwrap()
                .iter()
                .any(|call| call.ends_with("::delete"))
        })
        .await;
        assert_eq!(stand_in.items.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_failed_rotation_changes_nothing_and_a_failed_drop_still_deletes() {
        let fx = fixture();
        let (store, stand_in) = stand_in_store(&fx).await;
        store
            .set("A", &VALUE.into(), Some(vec!["w".into()]), None)
            .await
            .unwrap();
        let before = std::fs::read(fx.paths.vault_path()).unwrap();
        // A missing item is the backend's failure, from a put as from the rest.
        for code in ["VAULT_LOCKED", "SECRET_NOT_FOUND"] {
            *stand_in.fail_with.lock().unwrap() = Some(serde_json::json!({ "code": code }));
            let error = store
                .set("A", &"x-rotated-value".into(), None, None)
                .await
                .unwrap_err();
            assert_eq!(error.code, codes::BACKEND_ERROR);
            assert_eq!(std::fs::read(fx.paths.vault_path()).unwrap(), before);
        }
        // The worker cannot drop the value: the secret is gone anyway.
        assert!(store.delete("A").await.unwrap().is_some());
        assert!(store.get("A").await.unwrap().is_none());
        eventually_dropped("the attempted drop", || {
            stand_in
                .calls
                .lock()
                .unwrap()
                .iter()
                .any(|call| call.ends_with("::delete"))
        })
        .await;
    }

    #[tokio::test]
    async fn a_value_kept_for_a_record_the_vault_could_not_save_is_dropped() {
        let fx = fixture();
        let (store, stand_in) = stand_in_store(&fx).await;
        store.set("A", &VALUE.into(), None, None).await.unwrap();
        let result = with_unsaveable_vault(&fx, store.set("B", &VALUE.into(), None, None)).await;
        assert_eq!(result.unwrap_err().code, codes::VAULT_ERROR);
        assert!(store.get("B").await.unwrap().is_none());
        // Only A's item is left in the worker.
        eventually("B's unsaved item to be dropped", || {
            stand_in.items.lock().unwrap().len() == 1
        })
        .await;
    }

    #[tokio::test]
    async fn a_secret_keeps_its_worker_when_new_ones_go_to_another() {
        let fx = fixture();
        let (store, stand_in) = stand_in_store(&fx).await;
        store
            .set("A", &VALUE.into(), Some(vec!["w".into()]), None)
            .await
            .unwrap();
        store
            .set_backend(Some(Target {
                worker: "other-keeper".into(),
                timeout_ms: 2_000,
            }))
            .await;
        stand_in.calls.lock().unwrap().clear();
        assert_eq!(store.resolve("A", Some("w")).await.unwrap().expose(), VALUE);
        store.set("B", &VALUE.into(), None, None).await.unwrap();
        assert_eq!(
            stand_in.calls.lock().unwrap().as_slice(),
            ["vault-keeper::secrets::get", "other-keeper::secrets::put"]
        );
    }

    #[tokio::test]
    async fn a_rotation_the_vault_cannot_save_keeps_the_old_item() {
        let fx = fixture();
        let (store, stand_in) = stand_in_store(&fx).await;
        store
            .set("A", &VALUE.into(), Some(vec!["w".into()]), None)
            .await
            .unwrap();
        let kept = reference_of(&store, "A").await;
        let result =
            with_unsaveable_vault(&fx, store.set("A", &"x-rotated-value-1".into(), None, None))
                .await;
        assert_eq!(result.unwrap_err().code, codes::VAULT_ERROR);
        assert_eq!(store.resolve("A", Some("w")).await.unwrap().expose(), VALUE);
        eventually("the unsaved rotation's item to be dropped", || {
            stand_in.items.lock().unwrap().len() == 1
        })
        .await;
        assert_eq!(stand_in.value(&kept).as_deref(), Some(VALUE));

        // A compare-and-set the vault cannot save leaves the value it
        // compared against live, so the same call succeeds once it can.
        let (expected, swapped) = (VALUE.into(), "x-swapped-value-1".into());
        let swap = || {
            store.compare_and_set(
                "A",
                Some(&expected),
                &swapped,
                None,
                Some("w"),
                Instant::now(),
            )
        };
        let result = with_unsaveable_vault(&fx, swap()).await;
        assert_eq!(result.unwrap_err().code, codes::VAULT_ERROR);
        assert_eq!(stand_in.value(&kept).as_deref(), Some(VALUE));
        assert!(swap().await.unwrap().is_some());
        assert_eq!(
            store.resolve("A", Some("w")).await.unwrap().expose(),
            "x-swapped-value-1"
        );
        eventually_dropped("every item but the live one to be dropped", || {
            stand_in.items.lock().unwrap().len() == 1
        })
        .await;
    }

    #[tokio::test]
    async fn a_write_that_lands_late_leaves_only_an_item_nothing_points_at() {
        let fx = fixture();
        let (store, stand_in) = stand_in_store(&fx).await;
        store
            .set("A", &VALUE.into(), Some(vec!["w".into()]), None)
            .await
            .unwrap();
        let before = std::fs::read(fx.paths.vault_path()).unwrap();
        // The worker writes, but only after `secrets` stopped waiting.
        *stand_in.land_then_time_out.lock().unwrap() = Some("put");
        let late = store
            .compare_and_set(
                "A",
                Some(&VALUE.into()),
                &"x-late-value".into(),
                None,
                Some("w"),
                Instant::now(),
            )
            .await;
        *stand_in.land_then_time_out.lock().unwrap() = None;
        assert_eq!(late.unwrap_err().code, codes::SECRET_BACKEND_UNAVAILABLE);
        assert_eq!(std::fs::read(fx.paths.vault_path()).unwrap(), before);
        assert_eq!(store.resolve("A", Some("w")).await.unwrap().expose(), VALUE);
        // A later compare-and-set wins; the late value is in an item no
        // record points at.
        assert!(
            store
                .compare_and_set(
                    "A",
                    Some(&VALUE.into()),
                    &"x-later-value".into(),
                    None,
                    Some("w"),
                    Instant::now(),
                )
                .await
                .unwrap()
                .is_some()
        );
        assert_eq!(
            store.resolve("A", Some("w")).await.unwrap().expose(),
            "x-later-value"
        );
        let live = reference_of(&store, "A").await;
        let items = stand_in.items.lock().unwrap().clone();
        assert!(
            items
                .iter()
                .any(|(reference, value)| value == "x-late-value" && reference != &live)
        );
    }

    #[tokio::test]
    async fn compare_and_set_is_unavailable_without_its_worker() {
        let fx = fixture();
        let (store, stand_in) = stand_in_store(&fx).await;
        store
            .set("A", &VALUE.into(), Some(vec!["w".into()]), None)
            .await
            .unwrap();
        let before = std::fs::read(fx.paths.vault_path()).unwrap();
        *stand_in.missing.lock().unwrap() = true;
        let error = store
            .compare_and_set(
                "A",
                Some(&VALUE.into()),
                &"x-new-value-1".into(),
                None,
                Some("w"),
                Instant::now(),
            )
            .await
            .unwrap_err();
        assert_eq!(error.code, codes::SECRET_BACKEND_UNAVAILABLE);
        assert_eq!(std::fs::read(fx.paths.vault_path()).unwrap(), before);
    }

    /// Hold the stand-in's next `op` call, and wait (up to five seconds)
    /// until it is being held.
    async fn held(
        stand_in: &crate::backend::testing::StandIn,
        op: &'static str,
        start: impl std::future::Future<Output = ()>,
    ) -> std::sync::Arc<tokio::sync::Notify> {
        let gate = std::sync::Arc::new(tokio::sync::Notify::new());
        *stand_in.hold.lock().unwrap() = Some((op, gate.clone()));
        start.await;
        eventually(&format!("the stand-in to receive `{op}`"), || {
            stand_in.hold.lock().unwrap().is_none()
        })
        .await;
        gate
    }

    #[tokio::test]
    async fn a_slow_worker_delays_only_its_own_secrets() {
        let fx = fixture();
        let (store, stand_in) = stand_in_store(&fx).await;
        store
            .set("REMOTE", &VALUE.into(), Some(vec!["w".into()]), None)
            .await
            .unwrap();
        store.set_backend(None).await;
        store
            .set("LOCAL", &VALUE.into(), Some(vec!["w".into()]), None)
            .await
            .unwrap();
        let store = std::sync::Arc::new(store);

        // A resolve waiting on the worker.
        let mut slow = None;
        let gate = held(&stand_in, "get", async {
            let store = store.clone();
            slow = Some(tokio::spawn(async move {
                store.resolve("REMOTE", Some("w")).await
            }));
        })
        .await;
        let local = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            store.resolve("LOCAL", Some("w")),
        )
        .await
        .expect("a value the vault keeps does not wait for the worker");
        assert_eq!(local.unwrap().expose(), VALUE);
        // Revoked while the worker was answering: refused, as for the vault.
        store.access("REMOTE", vec![]).await.unwrap();
        gate.notify_one();
        assert_eq!(
            slow.unwrap().await.unwrap().unwrap_err().code,
            codes::SECRET_FORBIDDEN
        );
    }

    #[tokio::test]
    async fn a_resolve_answers_for_the_record_as_it_is_when_it_ends() {
        let fx = fixture();
        let (store, stand_in) = stand_in_store(&fx).await;
        store
            .set("A", &VALUE.into(), Some(vec!["w".into()]), None)
            .await
            .unwrap();
        let store = std::sync::Arc::new(store);
        let mut waiting = None;
        let resolve_held = |waiting: &mut Option<_>| {
            let store = store.clone();
            *waiting = Some(tokio::spawn(
                async move { store.resolve("A", Some("w")).await },
            ));
            async {}
        };

        // Rotated while the resolve waits, and A's old id reused by the
        // worker for another secret: answered with A's rotated value.
        let first = reference_of(&store, "A").await;
        let gate = held(&stand_in, "get", resolve_held(&mut waiting)).await;
        store
            .set("A", &"x-rotated-value-1".into(), None, None)
            .await
            .unwrap();
        eventually_dropped("A's old item to be dropped", || {
            stand_in.value(&first).is_none()
        })
        .await;
        stand_in
            .items
            .lock()
            .unwrap()
            .insert(first, "x-another-secret-value".into());
        gate.notify_one();
        assert_eq!(
            waiting.take().unwrap().await.unwrap().unwrap().expose(),
            "x-rotated-value-1"
        );

        // Changed again while it asks once more: unavailable, never a guess.
        let gate = held(&stand_in, "get", resolve_held(&mut waiting)).await;
        store
            .set("A", &"x-rotated-value-2".into(), None, None)
            .await
            .unwrap();
        let again = held(&stand_in, "get", async {
            gate.notify_one();
        })
        .await;
        store
            .set("A", &"x-rotated-value-3".into(), None, None)
            .await
            .unwrap();
        again.notify_one();
        assert_eq!(
            waiting.take().unwrap().await.unwrap().unwrap_err().code,
            codes::SECRET_BACKEND_UNAVAILABLE
        );

        // Deleted and created again in the vault while it waits: the vault's
        // value.
        let gate = held(&stand_in, "get", resolve_held(&mut waiting)).await;
        store.delete("A").await.unwrap();
        store.set_backend(None).await;
        store
            .set("A", &"x-vault-value".into(), Some(vec!["w".into()]), None)
            .await
            .unwrap();
        gate.notify_one();
        assert_eq!(
            waiting.take().unwrap().await.unwrap().unwrap().expose(),
            "x-vault-value"
        );

        // Deleted while it waits: no such secret.
        store.set_backend(Some(keeper("vault-keeper"))).await;
        store.delete("A").await.unwrap();
        store
            .set("A", &VALUE.into(), Some(vec!["w".into()]), None)
            .await
            .unwrap();
        let gate = held(&stand_in, "get", resolve_held(&mut waiting)).await;
        store.delete("A").await.unwrap();
        gate.notify_one();
        assert_eq!(
            waiting.take().unwrap().await.unwrap().unwrap_err().code,
            codes::SECRET_NOT_FOUND
        );
    }

    /// `future`'s output, which must not take five seconds.
    #[cfg(unix)]
    async fn in_time<T>(what: &str, future: impl std::future::Future<Output = T>) -> T {
        tokio::time::timeout(std::time::Duration::from_secs(5), future)
            .await
            .unwrap_or_else(|_| panic!("{what} waited for the worker's drop"))
    }

    // Waits on the drop of a replaced item, which only unix makes.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_reply_waits_for_no_drop() {
        let fx = fixture();
        let (store, stand_in) = stand_in_store(&fx).await;
        store
            .set("A", &VALUE.into(), Some(vec!["w".into()]), None)
            .await
            .unwrap();
        store.set_backend(None).await;
        store
            .set("LOCAL", &VALUE.into(), Some(vec!["w".into()]), None)
            .await
            .unwrap();
        store.set_backend(Some(keeper("vault-keeper"))).await;

        // A rotation answers while the worker is still dropping the old item,
        // and nothing else waits for that either.
        let old = reference_of(&store, "A").await;
        let gate = held(&stand_in, "delete", async {
            in_time(
                "a rotation",
                store.set("A", &"x-rotated-value".into(), None, None),
            )
            .await
            .unwrap();
        })
        .await;
        let local = in_time("a resolve", store.resolve("LOCAL", Some("w"))).await;
        assert_eq!(local.unwrap().expose(), VALUE);
        assert!(stand_in.value(&old).is_some());
        gate.notify_one();
        eventually_dropped("the old item to be dropped", || {
            stand_in.value(&old).is_none()
        })
        .await;

        // So does a delete.
        let gate = held(&stand_in, "delete", async {
            let deleted = in_time("a delete", store.delete("A")).await;
            assert!(deleted.unwrap().is_some());
        })
        .await;
        assert!(store.get("A").await.unwrap().is_none());
        gate.notify_one();
        eventually_dropped("the deleted secret's item to be dropped", || {
            stand_in.items.lock().unwrap().is_empty()
        })
        .await;
    }

    #[tokio::test]
    async fn a_reused_reference_is_refused_and_nothing_is_saved() {
        let fx = fixture();
        let (store, stand_in) = stand_in_store(&fx).await;
        store
            .set("A", &VALUE.into(), Some(vec!["w".into()]), None)
            .await
            .unwrap();
        let taken = store.state.lock().await.vault().unwrap().secrets["A"]
            .backend
            .clone()
            .unwrap()
            .reference;
        let before = std::fs::read(fx.paths.vault_path()).unwrap();
        // A backend that hands B the id A's item already has.
        *stand_in.answer.lock().unwrap() = Some(serde_json::json!({ "reference": taken }));
        let error = store
            .set("B", &"x-other-value-1".into(), None, None)
            .await
            .unwrap_err();
        assert_eq!(error.code, codes::BACKEND_ERROR);
        assert!(error.message.contains("INVALID_REPLY_REFERENCE"), "{error}");
        assert!(store.get("B").await.unwrap().is_none());
        assert_eq!(std::fs::read(fx.paths.vault_path()).unwrap(), before);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn an_old_item_is_dropped_only_once_the_vault_update_is_durable() {
        use std::os::unix::fs::PermissionsExt;
        let fx = fixture();
        let (store, stand_in) = stand_in_store(&fx).await;
        store
            .set("A", &VALUE.into(), Some(vec!["w".into()]), None)
            .await
            .unwrap();
        store.set("B", &VALUE.into(), None, None).await.unwrap();
        let (a, b) = (
            reference_of(&store, "A").await,
            reference_of(&store, "B").await,
        );
        // The vault's directory takes the rename but cannot be opened to
        // sync it, as on a platform that cannot sync a directory.
        let dir = &fx.paths.data_dir;
        let mode = |mode| std::fs::set_permissions(dir, std::fs::Permissions::from_mode(mode));
        mode(0o300).unwrap();
        if std::fs::File::open(dir).is_ok() {
            // Root opens it anyway: nothing to show.
            mode(0o700).unwrap();
            return;
        }
        let rotated = store
            .set("A", &"x-rotated-value-1".into(), None, None)
            .await;
        let deleted = store.delete("B").await;
        // The drops finish while the directory still cannot be synced.
        drops_done(&store).await;
        mode(0o700).unwrap();
        rotated.unwrap();
        assert!(deleted.unwrap().is_some());
        // Both old items are left where they are, not dropped.
        assert_eq!(stand_in.value(&a).as_deref(), Some(VALUE));
        assert_eq!(stand_in.value(&b).as_deref(), Some(VALUE));
        assert!(
            !stand_in
                .calls
                .lock()
                .unwrap()
                .iter()
                .any(|call| call.ends_with("::delete"))
        );
        assert_eq!(
            store.resolve("A", Some("w")).await.unwrap().expose(),
            "x-rotated-value-1"
        );
        // Once the directory syncs again, so do the drops.
        let second = reference_of(&store, "A").await;
        store
            .set("A", &"x-rotated-value-2".into(), None, None)
            .await
            .unwrap();
        eventually("the rotated-out item to be dropped", || {
            stand_in.value(&second).is_none()
        })
        .await;
    }

    /// The store with its worker's `timeout_ms` at the minimum, 1000.
    async fn hurried_store(
        fx: &Fixture,
    ) -> (
        std::sync::Arc<Store>,
        std::sync::Arc<crate::backend::testing::StandIn>,
    ) {
        let (store, stand_in) = stand_in_store(fx).await;
        store
            .set_backend(Some(Target {
                worker: "vault-keeper".into(),
                timeout_ms: 1_000,
            }))
            .await;
        store
            .set("A", &VALUE.into(), Some(vec!["w".into()]), None)
            .await
            .unwrap();
        (std::sync::Arc::new(store), stand_in)
    }

    /// The timeouts the stand-in was given for `op`.
    fn timeouts(stand_in: &crate::backend::testing::StandIn, op: &str) -> Vec<u64> {
        stand_in
            .timeouts
            .lock()
            .unwrap()
            .iter()
            .filter(|(function_id, _)| function_id.ends_with(&format!("::{op}")))
            .map(|(_, timeout)| *timeout)
            .collect()
    }

    #[tokio::test]
    async fn a_compare_and_set_answers_within_its_workers_timeout() {
        let fx = fixture();
        let (store, stand_in) = hurried_store(&fx).await;
        stand_in.timeouts.lock().unwrap().clear();
        let swap = |from: &'static str, to: &'static str| {
            let store = store.clone();
            async move {
                store
                    .compare_and_set(
                        "A",
                        Some(&from.into()),
                        &to.into(),
                        None,
                        Some("w"),
                        Instant::now(),
                    )
                    .await
            }
        };

        // Both calls fit: swapped, the write given what the read left.
        *stand_in.delay.lock().unwrap() = Some(std::time::Duration::from_millis(100));
        assert!(swap(VALUE, "x-swapped-value-1").await.unwrap().is_some());
        assert!(timeouts(&stand_in, "get")[0] <= 1_000);
        assert!(timeouts(&stand_in, "put")[0] <= 900);

        // The read takes most of it: the write gets only the rest, and the
        // caller hears back within the 1000 ms, not after two of them.
        stand_in.timeouts.lock().unwrap().clear();
        *stand_in.delay.lock().unwrap() = Some(std::time::Duration::from_millis(700));
        let before = std::fs::read(fx.paths.vault_path()).unwrap();
        let started = std::time::Instant::now();
        let error = swap("x-swapped-value-1", "x-too-late-value")
            .await
            .unwrap_err();
        assert_eq!(error.code, codes::SECRET_BACKEND_UNAVAILABLE);
        assert!(
            error
                .message
                .contains("less time was left than the write needs"),
            "{error}"
        );
        assert!(started.elapsed() < std::time::Duration::from_millis(1_300));
        // Less was left than the read took: the write is never started, so
        // no item is written that nothing would point at.
        assert!(timeouts(&stand_in, "put").is_empty());
        assert_eq!(std::fs::read(fx.paths.vault_path()).unwrap(), before);
        *stand_in.delay.lock().unwrap() = None;
        assert_eq!(
            store.resolve("A", Some("w")).await.unwrap().expose(),
            "x-swapped-value-1"
        );

        // The wait for the lock uses it all: answered in time while the lock
        // is still held, and the write is never started.
        let puts = timeouts(&stand_in, "put").len();
        let guard = store.state.lock().await;
        for (name, expected) in [("C", None), ("A", Some("x-swapped-value-1"))] {
            let started = std::time::Instant::now();
            let error = before_the_caller_gives_up(store.compare_and_set(
                name,
                expected.map(SecretString::from).as_ref(),
                &VALUE.into(),
                Some(vec!["w".into()]),
                Some("w"),
                Instant::now(),
            ))
            .await
            .unwrap_err();
            assert_eq!(error.code, codes::SECRET_BACKEND_UNAVAILABLE, "{name}");
            assert!(started.elapsed() < std::time::Duration::from_millis(1_500));
        }
        assert_eq!(timeouts(&stand_in, "put").len(), puts);
        drop(guard);
        assert!(store.get("C").await.unwrap().is_none());
    }

    /// `future`'s output, which must come within the five seconds a caller
    /// may wait.
    async fn before_the_caller_gives_up<T>(future: impl std::future::Future<Output = T>) -> T {
        tokio::time::timeout(std::time::Duration::from_secs(5), future)
            .await
            .expect("answered in time")
    }

    /// A compare-and-set of `A` from `from` to `to` by `w`, spawned.
    fn spawn_swap(
        store: &std::sync::Arc<Store>,
        from: &'static str,
        to: &'static str,
    ) -> tokio::task::JoinHandle<Result<Option<ChangedEvent>, SecretsError>> {
        let store = store.clone();
        tokio::spawn(async move {
            store
                .compare_and_set(
                    "A",
                    Some(&from.into()),
                    &to.into(),
                    None,
                    Some("w"),
                    Instant::now(),
                )
                .await
        })
    }

    #[tokio::test]
    async fn a_compare_and_set_waits_for_the_lock_to_commit_only_within_its_budget() {
        let fx = fixture();
        let (store, stand_in) = hurried_store(&fx).await;
        let live = reference_of(&store, "A").await;
        let started = std::time::Instant::now();
        let mut swap = None;
        let gate = held(&stand_in, "put", async {
            swap = Some(spawn_swap(&store, VALUE, "x-unsaved-value"));
        })
        .await;
        // The write is done, but the lock stays taken past the deadline.
        let guard = store.state.lock().await;
        gate.notify_one();
        let error = before_the_caller_gives_up(swap.unwrap())
            .await
            .unwrap()
            .unwrap_err();
        assert_eq!(error.code, codes::SECRET_BACKEND_UNAVAILABLE);
        assert!(started.elapsed() < std::time::Duration::from_millis(1_500));
        drop(guard);
        assert_eq!(reference_of(&store, "A").await, live);
        eventually("the unsaved item to be dropped", || {
            stand_in.items.lock().unwrap().len() == 1
        })
        .await;
    }

    #[tokio::test]
    async fn a_compare_and_set_of_a_worker_held_secret_waits_within_the_default_with_none_configured()
     {
        let fx = fixture();
        let (store, stand_in) = hurried_store(&fx).await;
        // No worker configured any more; `A`'s value is still kept by one.
        store.set_backend(None).await;
        assert!(store.worker_held.load(Ordering::Relaxed));
        let puts = timeouts(&stand_in, "put").len();
        // A request that came in most of the default budget ago, while the
        // lock stays taken: answered in time, and no write is started.
        let started = Instant::now()
            .checked_sub(Duration::from_millis(DEFAULT_TIMEOUT_MS - 300))
            .unwrap();
        let guard = store.state.lock().await;
        let waited = std::time::Instant::now();
        let error = before_the_caller_gives_up(store.compare_and_set(
            "A",
            Some(&VALUE.into()),
            &"x-swapped-value-1".into(),
            None,
            Some("w"),
            started,
        ))
        .await
        .unwrap_err();
        // It waited out the rest of the default budget, about 300 ms.
        assert!(waited.elapsed() >= Duration::from_millis(250));
        drop(guard);
        assert_eq!(error.code, codes::SECRET_BACKEND_UNAVAILABLE, "{error}");
        assert_eq!(timeouts(&stand_in, "put").len(), puts);

        // A vault that has been read and holds no such value is not taken to
        // hold one, so its wait stays unbounded, as before.
        let other = fixture();
        let plain = Store::new(other.paths.clone(), EnvKey::default());
        plain.list().await.unwrap();
        assert!(!plain.worker_held.load(Ordering::Relaxed));
    }

    #[tokio::test]
    async fn a_slow_read_leaves_the_write_only_what_it_needs() {
        let fx = fixture();
        let (store, stand_in) = hurried_store(&fx).await;
        *stand_in.delay_only.lock().unwrap() = Some("get");
        // A read of 400 of the 1000 ms leaves enough for the write.
        *stand_in.delay.lock().unwrap() = Some(std::time::Duration::from_millis(400));
        assert!(swap_now(&store, VALUE, "x-swapped-value-1").await.is_some());
        // A read of 1800 of 3000 ms leaves 1200: less than the read took,
        // but more than a write needs.
        store
            .set_backend(Some(Target {
                worker: "vault-keeper".into(),
                timeout_ms: 3_000,
            }))
            .await;
        stand_in.timeouts.lock().unwrap().clear();
        *stand_in.delay.lock().unwrap() = Some(std::time::Duration::from_millis(1_800));
        assert!(
            swap_now(&store, "x-swapped-value-1", "x-swapped-value-2")
                .await
                .is_some()
        );
        assert!(timeouts(&stand_in, "put")[0] <= 1_200);
        *stand_in.delay.lock().unwrap() = None;
        assert_eq!(
            store.resolve("A", Some("w")).await.unwrap().expose(),
            "x-swapped-value-2"
        );
    }

    async fn swap_now(store: &Store, from: &str, to: &str) -> Option<ChangedEvent> {
        store
            .compare_and_set(
                "A",
                Some(&from.into()),
                &to.into(),
                None,
                Some("w"),
                Instant::now(),
            )
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn a_vault_value_resolves_while_a_worker_is_written_or_read() {
        let fx = fixture();
        let (store, stand_in) = stand_in_store(&fx).await;
        store
            .set("A", &VALUE.into(), Some(vec!["w".into()]), None)
            .await
            .unwrap();
        store.set_backend(None).await;
        store
            .set("LOCAL", &VALUE.into(), Some(vec!["w".into()]), None)
            .await
            .unwrap();
        store.set_backend(Some(keeper("vault-keeper"))).await;
        let store = std::sync::Arc::new(store);
        let local = || async {
            let value = before_the_caller_gives_up(store.resolve("LOCAL", Some("w"))).await;
            assert_eq!(value.unwrap().expose(), VALUE);
        };

        // While a set's write is held.
        let mut set = None;
        let gate = held(&stand_in, "put", async {
            let store = store.clone();
            set = Some(tokio::spawn(async move {
                store
                    .set("A", &"x-rotated-value-1".into(), None, None)
                    .await
            }));
        })
        .await;
        local().await;
        gate.notify_one();
        set.unwrap().await.unwrap().unwrap();

        // While a compare-and-set's read is held.
        let mut swap = None;
        let gate = held(&stand_in, "get", async {
            swap = Some(spawn_swap(&store, "x-rotated-value-1", "x-swapped-value-1"));
        })
        .await;
        local().await;
        gate.notify_one();
        assert!(swap.unwrap().await.unwrap().unwrap().is_some());
        assert_eq!(
            store.resolve("A", Some("w")).await.unwrap().expose(),
            "x-swapped-value-1"
        );
    }

    #[tokio::test]
    async fn a_compare_and_set_that_the_record_moved_past_writes_nothing_pointed_at() {
        let fx = fixture();
        let (store, stand_in) = stand_in_store(&fx).await;
        store
            .set("A", &VALUE.into(), Some(vec!["w".into()]), None)
            .await
            .unwrap();
        let store = std::sync::Arc::new(store);
        let only_the_live_item = || {
            let store = store.clone();
            let stand_in = stand_in.clone();
            async move {
                let live = reference_of(&store, "A").await;
                eventually_dropped("every item but the live one to be dropped", || {
                    let items = stand_in.items.lock().unwrap();
                    items.len() == 1 && items.contains_key(&live)
                })
                .await;
            }
        };

        // Rotated while it reads.
        let mut swap = None;
        let gate = held(&stand_in, "get", async {
            swap = Some(spawn_swap(&store, VALUE, "x-swapped-value-1"));
        })
        .await;
        store
            .set("A", &"x-rotated-value-1".into(), None, None)
            .await
            .unwrap();
        gate.notify_one();
        assert!(swap.unwrap().await.unwrap().unwrap().is_none());
        only_the_live_item().await;

        // Rotated while it writes.
        let mut swap = None;
        let gate = held(&stand_in, "put", async {
            swap = Some(spawn_swap(&store, "x-rotated-value-1", "x-swapped-value-2"));
        })
        .await;
        store
            .set("A", &"x-rotated-value-2".into(), None, None)
            .await
            .unwrap();
        gate.notify_one();
        assert!(swap.unwrap().await.unwrap().unwrap().is_none());
        only_the_live_item().await;

        // Revoked while it writes.
        let mut swap = None;
        let gate = held(&stand_in, "put", async {
            swap = Some(spawn_swap(&store, "x-rotated-value-2", "x-swapped-value-3"));
        })
        .await;
        store.access("A", vec![]).await.unwrap();
        gate.notify_one();
        assert!(swap.unwrap().await.unwrap().unwrap().is_none());
        only_the_live_item().await;
        store.access("A", vec!["w".into()]).await.unwrap();
        assert_eq!(
            store.resolve("A", Some("w")).await.unwrap().expose(),
            "x-rotated-value-2"
        );
    }

    #[tokio::test]
    async fn of_two_compare_and_sets_on_a_worker_value_one_wins() {
        let fx = fixture();
        let (store, stand_in) = stand_in_store(&fx).await;
        store
            .set("A", &VALUE.into(), Some(vec!["w".into()]), None)
            .await
            .unwrap();
        let store = std::sync::Arc::new(store);
        // Both have compared; the first one's write is held while the
        // second one commits.
        let mut first = None;
        let gate = held(&stand_in, "put", async {
            first = Some(spawn_swap(&store, VALUE, "x-first-value"));
        })
        .await;
        assert!(swap_now(&store, VALUE, "x-second-value").await.is_some());
        gate.notify_one();
        assert!(first.unwrap().await.unwrap().unwrap().is_none());
        assert_eq!(
            store.resolve("A", Some("w")).await.unwrap().expose(),
            "x-second-value"
        );
        // And left to race on their own.
        let (a, b) = tokio::join!(
            spawn_swap(&store, "x-second-value", "x-third-value-a"),
            spawn_swap(&store, "x-second-value", "x-third-value-b"),
        );
        let (a, b) = (a.unwrap().unwrap(), b.unwrap().unwrap());
        assert_eq!(usize::from(a.is_some()) + usize::from(b.is_some()), 1);
        let live = reference_of(&store, "A").await;
        eventually_dropped("every item but the live one to be dropped", || {
            let items = stand_in.items.lock().unwrap();
            items.len() == 1 && items.contains_key(&live)
        })
        .await;
    }

    #[tokio::test]
    async fn a_set_that_races_a_delete_creates_the_secret_again() {
        let fx = fixture();
        let (store, stand_in) = stand_in_store(&fx).await;
        store
            .set("A", &VALUE.into(), Some(vec!["w".into()]), None)
            .await
            .unwrap();
        let store = std::sync::Arc::new(store);
        let mut set = None;
        let gate = held(&stand_in, "put", async {
            let store = store.clone();
            set = Some(tokio::spawn(async move {
                store
                    .set("A", &"x-after-delete".into(), Some(vec!["w".into()]), None)
                    .await
            }));
        })
        .await;
        assert!(store.delete("A").await.unwrap().is_some());
        gate.notify_one();
        let (_, event) = set.unwrap().await.unwrap().unwrap();
        assert_eq!(event.action, ChangeAction::Created);
        assert_eq!(
            store.resolve("A", Some("w")).await.unwrap().expose(),
            "x-after-delete"
        );
        let live = reference_of(&store, "A").await;
        eventually_dropped("the deleted secret's item to be dropped", || {
            let items = stand_in.items.lock().unwrap();
            items.len() == 1 && items.contains_key(&live)
        })
        .await;
    }

    #[tokio::test]
    async fn a_write_that_lands_after_a_later_commit_changes_nothing() {
        let fx = fixture();
        let (store, stand_in) = hurried_store(&fx).await;
        // The first compare-and-set's write is held past its time: it gives
        // up while the worker has not written yet.
        let mut first = None;
        held(&stand_in, "put", async {
            let store = store.clone();
            first = Some(tokio::spawn(async move {
                store
                    .compare_and_set(
                        "A",
                        Some(&VALUE.into()),
                        &"x-late-value".into(),
                        None,
                        Some("w"),
                        Instant::now(),
                    )
                    .await
            }));
        })
        .await;
        assert_eq!(
            first.unwrap().await.unwrap().unwrap_err().code,
            codes::SECRET_BACKEND_UNAVAILABLE
        );
        // A later one commits.
        assert!(
            store
                .compare_and_set(
                    "A",
                    Some(&VALUE.into()),
                    &"x-later-value".into(),
                    None,
                    Some("w"),
                    Instant::now(),
                )
                .await
                .unwrap()
                .is_some()
        );
        let live = reference_of(&store, "A").await;
        // Then the first write lands.
        stand_in.land_late();
        let items = stand_in.items.lock().unwrap().clone();
        let (late, _) = items
            .iter()
            .find(|(_, value)| *value == "x-late-value")
            .expect("the late write landed");
        assert_ne!(late, &live);
        assert_eq!(reference_of(&store, "A").await, live);
        assert_eq!(
            store.resolve("A", Some("w")).await.unwrap().expose(),
            "x-later-value"
        );
        let vault = store.state.lock().await.vault().unwrap().clone();
        assert!(
            vault.secrets.values().all(|record| record
                .backend
                .as_ref()
                .map(|remote| &remote.reference)
                != Some(late))
        );
    }

    #[tokio::test]
    async fn a_resolve_asked_again_uses_the_setting_it_was_chosen_under() {
        let fx = fixture();
        let (store, stand_in) = stand_in_store(&fx).await;
        store
            .set("A", &VALUE.into(), Some(vec!["w".into()]), None)
            .await
            .unwrap();
        let store = std::sync::Arc::new(store);
        let mut waiting = None;
        let gate = held(&stand_in, "get", async {
            let store = store.clone();
            waiting = Some(tokio::spawn(
                async move { store.resolve("A", Some("w")).await },
            ));
        })
        .await;
        // Meanwhile A is made again on another worker, with its own timeout.
        store.delete("A").await.unwrap();
        store
            .set_backend(Some(Target {
                worker: "other-keeper".into(),
                timeout_ms: 1_500,
            }))
            .await;
        store
            .set("A", &"x-moved-value-1".into(), Some(vec!["w".into()]), None)
            .await
            .unwrap();
        stand_in.timeouts.lock().unwrap().clear();
        gate.notify_one();
        assert_eq!(
            waiting.unwrap().await.unwrap().unwrap().expose(),
            "x-moved-value-1"
        );
        // The call gets the 1500 ms budget less what finding its host took.
        let gets: Vec<_> = stand_in
            .timeouts
            .lock()
            .unwrap()
            .iter()
            .filter(|(function_id, _)| function_id.ends_with("::get"))
            .cloned()
            .collect();
        assert!(
            matches!(
                gets.as_slice(),
                [(function_id, timeout)]
                    if function_id == "other-keeper::secrets::get"
                        && (751..=1_500).contains(timeout)
            ),
            "{gets:?}"
        );
    }

    /// `millis` ago.
    fn ago(millis: u64) -> Instant {
        Instant::now()
            .checked_sub(Duration::from_millis(millis))
            .unwrap()
    }

    #[tokio::test]
    async fn a_create_with_too_little_left_starts_no_write() {
        let fx = fixture();
        let (store, stand_in) = hurried_store(&fx).await;
        let puts = timeouts(&stand_in, "put").len();
        let create = |started| {
            let store = store.clone();
            async move {
                store
                    .compare_and_set(
                        "C",
                        None,
                        &VALUE.into(),
                        Some(vec!["w".into()]),
                        Some("w"),
                        started,
                    )
                    .await
            }
        };
        // 300 of the 1000 ms are left, and no read measured the worker: a
        // write needs half its `timeout_ms`, so none is started.
        let error = create(ago(700)).await.unwrap_err();
        assert_eq!(error.code, codes::SECRET_BACKEND_UNAVAILABLE);
        assert!(
            error
                .message
                .contains("less time was left than the write needs"),
            "{error}"
        );
        assert_eq!(timeouts(&stand_in, "put").len(), puts);
        assert!(store.get("C").await.unwrap().is_none());
        // With 800 ms left, it writes.
        assert!(create(ago(200)).await.unwrap().is_some());
        // Under a millisecond is no time at all: a worker would be given 0.
        let values = Values::Worker {
            target: keeper("vault-keeper"),
            caller: None,
        };
        let soon = Instant::now() + Duration::from_micros(500);
        let error = values.within(Some(soon), Duration::ZERO).err().unwrap();
        assert!(error.message.contains("no time was left"), "{error}");
    }

    #[tokio::test]
    async fn a_compare_and_set_counts_from_when_the_request_came_in() {
        let fx = fixture();
        let (store, stand_in) = hurried_store(&fx).await;
        stand_in.timeouts.lock().unwrap().clear();
        let swap = |from: &'static str, to: &'static str, started| {
            let store = store.clone();
            async move {
                store
                    .compare_and_set(
                        "A",
                        Some(&from.into()),
                        &to.into(),
                        None,
                        Some("w"),
                        started,
                    )
                    .await
            }
        };
        // Whatever ran before the store, the caller lookup say, took 600 ms:
        // the read and the write get only the 400 left.
        assert!(
            swap(VALUE, "x-swapped-value-1", ago(600))
                .await
                .unwrap()
                .is_some()
        );
        assert!(timeouts(&stand_in, "get")[0] <= 400);
        assert!(timeouts(&stand_in, "put")[0] <= 400);
        // It took all of it: neither is asked.
        stand_in.timeouts.lock().unwrap().clear();
        let error = swap("x-swapped-value-1", "x-swapped-value-2", ago(1_000))
            .await
            .unwrap_err();
        assert_eq!(error.code, codes::SECRET_BACKEND_UNAVAILABLE);
        assert!(error.message.contains("no time was left"), "{error}");
        assert!(stand_in.timeouts.lock().unwrap().is_empty());
        assert_eq!(
            store.resolve("A", Some("w")).await.unwrap().expose(),
            "x-swapped-value-1"
        );
    }

    #[tokio::test]
    async fn a_set_that_finds_the_secret_made_in_the_vault_meanwhile_keeps_it_there() {
        let fx = fixture();
        let (store, stand_in) = stand_in_store(&fx).await;
        let store = std::sync::Arc::new(store);
        let mut set = None;
        let gate = held(&stand_in, "put", async {
            let store = store.clone();
            set = Some(tokio::spawn(async move {
                store
                    .set(
                        "A",
                        &"x-worker-value-1".into(),
                        Some(vec!["w".into()]),
                        None,
                    )
                    .await
            }));
        })
        .await;
        // Meanwhile another write makes A in the vault, and new secrets go
        // to the worker again.
        store.set_backend(None).await;
        store
            .set("A", &VALUE.into(), Some(vec!["w".into()]), None)
            .await
            .unwrap();
        store.set_backend(Some(keeper("vault-keeper"))).await;
        gate.notify_one();
        let (meta, event) = set.unwrap().await.unwrap().unwrap();
        // The set started over, and A stays where it was made.
        assert_eq!(event.action, ChangeAction::Rotated);
        assert!(meta.backend.is_none());
        let record = store.state.lock().await.vault().unwrap().secrets["A"].clone();
        assert!(record.backend.is_none() && !record.ciphertext.is_empty());
        assert_eq!(
            store.resolve("A", Some("w")).await.unwrap().expose(),
            "x-worker-value-1"
        );
        eventually("the unused item to be dropped", || {
            stand_in.items.lock().unwrap().is_empty()
        })
        .await;
    }

    #[tokio::test]
    async fn a_name_kept_for_one_use_values_is_refused_unless_it_was_there() {
        let fx = fixture();
        let store = Store::new(fx.paths.clone(), EnvKey::default());
        let name = "once.0123456789abcdef0123456789abcdef";
        let value = SecretString::from(VALUE);
        let grants = Some(vec!["w".to_owned()]);
        let refused = [
            store.set(name, &value, None, None).await.err(),
            store
                .compare_and_set(
                    name,
                    None,
                    &value,
                    grants.clone(),
                    Some("w"),
                    Instant::now(),
                )
                .await
                .err(),
            store.access(name, vec!["w".into()]).await.err(),
            store.set_env(name, Some(&value), None, None).await.err(),
            store.set_env(name, None, grants.clone(), None).await.err(),
        ];
        for error in refused {
            assert_eq!(error.expect("refused").code, codes::INVALID_REQUEST);
        }
        assert!(store.list_all().await.unwrap().is_empty());
        assert!(!dotenv(&fx).exists());

        // One from before is an ordinary secret: rotated, shared, resolved.
        store.set("A", &value, grants, None).await.unwrap();
        {
            let mut state = store.state.lock().await;
            let mut vault = state.vault().unwrap().clone();
            let mut record = vault.secrets.remove("A").unwrap();
            record.name = name.into();
            vault.secrets.insert(name.into(), record);
            state.commit(vault).unwrap();
        }
        let next = SecretString::from("x-rotated-value-1");
        store.set(name, &next, None, None).await.unwrap();
        store.access(name, vec!["v".into()]).await.unwrap();
        let read = store.resolve(name, Some("v")).await.unwrap();
        assert_eq!(read.expose(), next.expose());
        store.delete(name).await.unwrap().unwrap();
        assert!(store.set(name, &next, None, None).await.is_err());
    }

    #[tokio::test]
    async fn a_reload_while_a_worker_is_written_starts_the_write_over() {
        let first = fixture();
        let second = fixture();
        let (store, stand_in) = stand_in_store(&first).await;
        let store = std::sync::Arc::new(store);
        let reload = || store.apply_config(second.paths.clone(), None);

        // A set.
        let mut set = None;
        let gate = held(&stand_in, "put", async {
            let store = store.clone();
            set = Some(tokio::spawn(async move {
                store
                    .set("A", &"x-reloaded-value-1".into(), None, None)
                    .await
            }));
        })
        .await;
        assert!(reload().await);
        gate.notify_one();
        set.unwrap().await.unwrap().unwrap();

        // A compare-and-set that creates.
        store
            .apply_config(first.paths.clone(), Some(keeper("vault-keeper")))
            .await;
        let mut swap = None;
        let gate = held(&stand_in, "put", async {
            let store = store.clone();
            swap = Some(tokio::spawn(async move {
                store
                    .compare_and_set(
                        "B",
                        None,
                        &"x-reloaded-value-2".into(),
                        Some(vec!["w".into()]),
                        Some("w"),
                        Instant::now(),
                    )
                    .await
            }));
        })
        .await;
        assert!(reload().await);
        gate.notify_one();
        assert!(swap.unwrap().await.unwrap().unwrap().is_some());

        // Both are in the new vault, sealed there as it says; the old vault
        // has neither, and the worker keeps nothing.
        let vault = store.state.lock().await.vault().unwrap().clone();
        for name in ["A", "B"] {
            let record = &vault.secrets[name];
            assert!(record.backend.is_none() && !record.ciphertext.is_empty());
        }
        assert!(
            Store::new(first.paths.clone(), EnvKey::default())
                .list()
                .await
                .unwrap()
                .is_empty()
        );
        eventually("the unused items to be dropped", || {
            stand_in.items.lock().unwrap().is_empty()
        })
        .await;
    }

    #[tokio::test]
    async fn a_write_whose_worker_keeps_changing_gives_up() {
        let fx = fixture();
        let (store, stand_in) = stand_in_store(&fx).await;
        let store = std::sync::Arc::new(store);
        let mut set = None;
        let mut gate = held(&stand_in, "put", async {
            let store = store.clone();
            set = Some(tokio::spawn(async move {
                store.set("A", &VALUE.into(), None, None).await
            }));
        })
        .await;
        // Each time it has asked a worker, new secrets go to another one.
        for attempt in 0..ATTEMPTS {
            let worker = ["other-keeper", "vault-keeper"][attempt % 2];
            store.set_backend(Some(keeper(worker))).await;
            if attempt + 1 < ATTEMPTS {
                let previous = gate;
                gate = held(&stand_in, "put", async move {
                    previous.notify_one();
                })
                .await;
            }
        }
        gate.notify_one();
        let error = set.unwrap().await.unwrap().unwrap_err();
        assert_eq!(error.code, codes::SECRET_BACKEND_UNAVAILABLE);
        assert!(error.message.contains("kept changing"), "{error}");
        assert_eq!(timeouts(&stand_in, "put").len(), ATTEMPTS);
        assert!(store.get("A").await.unwrap().is_none());
        eventually("the unused items to be dropped", || {
            stand_in.items.lock().unwrap().is_empty()
        })
        .await;
    }

    #[tokio::test]
    async fn a_failed_read_keeps_its_error_when_the_vault_stays_busy() {
        let fx = fixture();
        let (store, stand_in) = hurried_store(&fx).await;
        let mut swap = None;
        let gate = held(&stand_in, "get", async {
            swap = Some(spawn_swap(&store, VALUE, "x-swapped-value-1"));
        })
        .await;
        *stand_in.fail_with.lock().unwrap() =
            Some(serde_json::json!({ "code": "BACKEND_AUTH_FAILED" }));
        // The read fails while the lock is taken past the deadline.
        let guard = store.state.lock().await;
        gate.notify_one();
        let error = before_the_caller_gives_up(swap.unwrap())
            .await
            .unwrap()
            .unwrap_err();
        drop(guard);
        assert_eq!(error.code, codes::BACKEND_AUTH_FAILED, "{error}");
    }

    #[tokio::test]
    async fn a_failed_read_keeps_its_error_across_a_reload() {
        let fx = fixture();
        let other = fixture();
        let (store, stand_in) = hurried_store(&fx).await;
        let mut swap = None;
        let gate = held(&stand_in, "get", async {
            swap = Some(spawn_swap(&store, VALUE, "x-swapped-value-1"));
        })
        .await;
        // The read fails after a reload to a vault without `A`: that says
        // nothing about the record read, so it is no lost swap.
        *stand_in.fail_with.lock().unwrap() =
            Some(serde_json::json!({ "code": "BACKEND_AUTH_FAILED" }));
        assert!(store.apply_config(other.paths.clone(), None).await);
        gate.notify_one();
        let error = swap.unwrap().await.unwrap().unwrap_err();
        assert_eq!(error.code, codes::BACKEND_AUTH_FAILED, "{error}");
    }

    #[tokio::test]
    async fn a_lost_swap_drops_no_item_a_record_points_at() {
        let fx = fixture();
        let (store, stand_in) = stand_in_store(&fx).await;
        store
            .set("A", &VALUE.into(), Some(vec!["w".into()]), None)
            .await
            .unwrap();
        let taken = reference_of(&store, "A").await;
        let store = std::sync::Arc::new(store);
        // A backend that hands a swap A's id.
        *stand_in.answer.lock().unwrap() = Some(serde_json::json!({ "reference": taken }));
        let mut swap = None;
        let gate = held(&stand_in, "put", async {
            let store = store.clone();
            swap = Some(tokio::spawn(async move {
                store
                    .compare_and_set(
                        "B",
                        None,
                        &"x-other-value-1".into(),
                        Some(vec!["w".into()]),
                        Some("w"),
                        Instant::now(),
                    )
                    .await
            }));
        })
        .await;
        // B is made in the vault meanwhile: the swap is lost.
        store.set_backend(None).await;
        store
            .set("B", &"x-vault-value-1".into(), None, None)
            .await
            .unwrap();
        gate.notify_one();
        assert!(swap.unwrap().await.unwrap().unwrap().is_none());
        *stand_in.answer.lock().unwrap() = None;
        drops_done(&store).await;
        assert!(
            !stand_in
                .calls
                .lock()
                .unwrap()
                .iter()
                .any(|call| call.ends_with("::delete"))
        );
        assert_eq!(stand_in.value(&taken).as_deref(), Some(VALUE));
        assert_eq!(store.resolve("A", Some("w")).await.unwrap().expose(), VALUE);
    }
}
