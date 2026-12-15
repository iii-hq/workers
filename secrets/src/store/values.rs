//! Where a vault secret's value lives. The store writes, reads and drops
//! values only through [`Values`]; a record keeps what finds its value
//! again, and the hint, fingerprint and allowlist stay in the record
//! whichever way the value is kept.
use std::time::{Duration, Instant};

use super::State;
use crate::backend::{self, Caller, DEFAULT_TIMEOUT_MS, MIN_TIMEOUT_MS, Target};
use crate::error::{SecretsError, codes};
use crate::keys::EnvKey;
use crate::secret::SecretString;
use crate::vault::{RemoteValue, SecretRecord};

#[derive(Clone)]
pub(super) enum Values<'a> {
    /// Sealed into the record itself under the master key.
    File,
    /// Kept by another worker (`backend: worker`).
    Worker {
        target: Target,
        caller: Option<&'a dyn Caller>,
    },
}

/// Who keeps values outside the vault: the caller that reaches them, and
/// the worker new secrets go to.
#[derive(Clone, Copy)]
pub(super) struct Remotes<'a> {
    pub caller: Option<&'a dyn Caller>,
    pub configured: Option<&'a Target>,
}

impl<'a> Values<'a> {
    /// Where `record`'s value lives. A secret stays where it was created,
    /// whatever the setting says now; the configured timeout applies when
    /// it names the same worker.
    pub(super) fn of(record: &SecretRecord, remotes: Remotes<'a>) -> Self {
        match &record.backend {
            None => Self::File,
            Some(remote) => Self::holding(remote, remotes),
        }
    }

    /// Where `record`'s value lives, or a new secret's when there is none.
    pub(super) fn at(record: Option<&SecretRecord>, remotes: Remotes<'a>) -> Self {
        match record {
            Some(record) => Self::of(record, remotes),
            None => Self::for_new(remotes),
        }
    }

    /// The worker that keeps `remote`.
    fn holding(remote: &RemoteValue, remotes: Remotes<'a>) -> Self {
        Self::Worker {
            target: match remotes.configured {
                Some(target) if target.worker == remote.worker => target.clone(),
                _ => Target {
                    worker: remote.worker.clone(),
                    timeout_ms: DEFAULT_TIMEOUT_MS,
                },
            },
            caller: remotes.caller,
        }
    }

    /// Where a secret that does not exist yet keeps its value.
    pub(super) fn for_new(remotes: Remotes<'a>) -> Self {
        match remotes.configured {
            None => Self::File,
            Some(target) => Self::Worker {
                target: target.clone(),
                caller: remotes.caller,
            },
        }
    }

    /// When a call that began at `started` runs out of time: the worker's
    /// `timeout_ms` after it; `None` for the vault.
    pub(super) fn deadline(&self, started: Instant) -> Option<Instant> {
        match self {
            Self::File => None,
            Self::Worker { target, .. } => Some(started + Duration::from_millis(target.timeout_ms)),
        }
    }

    /// The worker that keeps the value; `None` for the vault.
    pub(super) fn worker(&self) -> Option<&str> {
        match self {
            Self::File => None,
            Self::Worker { target, .. } => Some(&target.worker),
        }
    }

    /// What a write needs left when no read measured the worker: half its
    /// `timeout_ms`, at most `MIN_TIMEOUT_MS`. A guess, as any floor is.
    pub(super) fn unmeasured_write(&self) -> Duration {
        match self {
            Self::File => Duration::ZERO,
            Self::Worker { target, .. } => {
                Duration::from_millis(MIN_TIMEOUT_MS.min(target.timeout_ms / 2))
            }
        }
    }

    /// The same, with a worker given only the time left before `deadline`,
    /// and not asked at all when less than `at_least` is left. Under a
    /// millisecond counts as none: the worker's `timeout_ms` would be 0.
    pub(super) fn within(
        &self,
        deadline: Option<Instant>,
        at_least: Duration,
    ) -> Result<Self, SecretsError> {
        match (self.clone(), deadline) {
            (Self::Worker { mut target, caller }, Some(deadline)) => {
                let left = deadline.saturating_duration_since(Instant::now());
                let short = if left < Duration::from_millis(1) {
                    Some("no time was left")
                } else if left < at_least {
                    Some("less time was left than the write needs")
                } else {
                    None
                };
                if let Some(short) = short {
                    return Err(SecretsError::new(
                        codes::SECRET_BACKEND_UNAVAILABLE,
                        format!(
                            "`{}` was not asked: {short} of the {} ms this call may take",
                            target.worker, target.timeout_ms
                        ),
                    ));
                }
                target.timeout_ms = target
                    .timeout_ms
                    .min(u64::try_from(left.as_millis()).unwrap_or(u64::MAX));
                Ok(Self::Worker { target, caller })
            }
            (values, _) => Ok(values),
        }
    }

    /// Keep `value` for `name` in a new item of the worker, asked without
    /// the vault lock; an error for a value the vault itself keeps. Always a
    /// new item: the one a record points at stays live until the vault has
    /// saved the record that no longer does, and a write that lands late or
    /// is never saved leaves only an item nothing points at.
    pub(super) async fn put_to_worker(
        &self,
        name: &str,
        value: &SecretString,
    ) -> Result<RemoteValue, SecretsError> {
        match self {
            Self::File => Err(SecretsError::vault(format!(
                "`{name}` is kept in the vault, not by a worker"
            ))),
            Self::Worker { target, caller } => Ok(RemoteValue {
                worker: target.worker.clone(),
                reference: backend::put(reachable(*caller)?, target, name, value).await?,
            }),
        }
    }

    /// The value `record` refers to.
    pub(super) async fn get(
        &self,
        state: &mut State,
        env_key: &EnvKey,
        record: &SecretRecord,
    ) -> Result<SecretString, SecretsError> {
        match self {
            Self::File => {
                let name = &record.name;
                let sealed = record.sealed()?;
                let plaintext = state.key(env_key, false)?.open(name, &sealed)?;
                std::str::from_utf8(&plaintext)
                    .map(SecretString::from)
                    .map_err(|_| {
                        SecretsError::vault(format!("stored value for `{name}` is not UTF-8"))
                    })
            }
            Self::Worker { .. } => self.get_from_worker(record).await,
        }
    }

    /// The value a worker keeps for `record`, asked without the vault lock;
    /// an error for a value the vault itself keeps.
    pub(super) async fn get_from_worker(
        &self,
        record: &SecretRecord,
    ) -> Result<SecretString, SecretsError> {
        match self {
            Self::File => Err(SecretsError::vault(format!(
                "`{}` is kept in the vault, not by a worker",
                record.name
            ))),
            Self::Worker { target, caller } => {
                let reference = record
                    .backend
                    .as_ref()
                    .map(|remote| remote.reference.as_str())
                    .unwrap_or_default();
                backend::get(reachable(*caller)?, target, &record.name, reference).await
            }
        }
    }

    /// Whether `record`'s value is exactly `expected`, byte for byte.
    pub(super) async fn matches(
        &self,
        state: &mut State,
        env_key: &EnvKey,
        record: &SecretRecord,
        expected: &SecretString,
    ) -> Result<bool, SecretsError> {
        match self {
            Self::File => {
                let plaintext = state
                    .key(env_key, false)?
                    .open(&record.name, &record.sealed()?)?;
                Ok(plaintext.as_slice() == expected.expose().as_bytes())
            }
            Self::Worker { .. } => {
                Ok(self.get(state, env_key, record).await?.expose() == expected.expose())
            }
        }
    }

    /// Drop the item `remote` that a worker keeps for `name`, which no
    /// committed record points at. A worker that cannot drop it is logged,
    /// not an error: the secret is gone, or moved on, either way.
    pub(super) async fn delete(name: &str, remote: &RemoteValue, remotes: Remotes<'a>) {
        let Self::Worker { target, caller } = Values::holding(remote, remotes) else {
            return;
        };
        let result = match reachable(caller) {
            Ok(caller) => backend::delete(caller, &target, name, &remote.reference).await,
            Err(error) => Err(error),
        };
        if let Err(error) = result {
            tracing::warn!(
                name,
                worker = target.worker,
                code = error.code,
                "the worker that kept this secret's value did not drop it"
            );
        }
    }
}

/// Where a write's new value went: sealed into the record under the vault
/// lock, or to an item a worker already keeps.
pub(super) enum Placed {
    Sealed,
    Kept(RemoteValue),
}

impl Placed {
    /// Leave in `record` (a new record, or a copy of the stored one) what
    /// finds `value` again.
    pub(super) fn apply(
        &self,
        state: &mut State,
        env_key: &EnvKey,
        record: &mut SecretRecord,
        value: &SecretString,
    ) -> Result<(), SecretsError> {
        match self {
            Self::Sealed => {
                let sealed = state
                    .key(env_key, true)?
                    .seal(&record.name, value.expose().as_bytes())?;
                record.set_sealed(&sealed);
            }
            Self::Kept(remote) => {
                record.backend = Some(remote.clone());
                record.nonce.clear();
                record.ciphertext.clear();
            }
        }
        Ok(())
    }
}

fn reachable(caller: Option<&dyn Caller>) -> Result<&dyn Caller, SecretsError> {
    caller.ok_or_else(|| {
        SecretsError::new(
            codes::SECRET_BACKEND_UNAVAILABLE,
            "this worker has no engine connection to reach the worker that keeps the value",
        )
    })
}
