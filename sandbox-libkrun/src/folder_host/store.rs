// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Owner of one flat data namespace, not a verifier for arbitrary directories.
//! Logical owners have sealed regular-file identities. Only the private mounted
//! owner can bind the running data service to a newly created kernel mount.

use super::{PinId, ReadAttempt, ReadOffer, client};
use crate::wire::SealRun;
use std::fs::File;
use std::io;
use std::num::NonZeroU64;
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::thread::JoinHandle;
use uuid::Uuid;

mod data;
mod lease;
mod mounted;
mod persistent;
mod placement;
mod session;
pub(super) use mounted::MountedOwner;
pub(super) use session::{MTAB, unmount_ready};
mod pins;
mod publish;
pub(super) mod publisher;
pub(super) use data::Publisher;
pub(super) use lease::Lease;
#[cfg(test)]
mod tests;

fn denied(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, reason)
}
fn lock<T>(m: &Mutex<T>) -> io::Result<MutexGuard<'_, T>> {
    m.lock()
        .map_err(|_| denied("live-dir-v1: owner state unavailable"))
}

struct Policy {
    retired: bool,
    issuer: Weak<HostAuthority>,
    generation: NonZeroU64,
    active: Option<Arc<lease::Serving>>,
}

/// In-process administrator capability. It is neither serializable nor given
/// to a publisher. Only one pending/active enrollment fits this profile.
pub(super) struct Owner {
    project: File,
    folder: File,
    data: Publisher,
    policy: Arc<Mutex<Policy>>,
}

pub(crate) struct HostAuthority {
    policy: Weak<Mutex<Policy>>,
    data: Publisher,
    expected: ReadAttempt,
    generation: NonZeroU64,
    used: Mutex<bool>,
}

type Issued = (
    ReadAttempt,
    UnixStream,
    client::Activation,
    JoinHandle<io::Result<()>>,
);

impl Owner {
    /// `scratch` is the launcher's provisioning workspace, not a folder grant.
    /// Never enumerate it, import a file, or create/modify a named directory.
    pub(super) fn provision(scratch: &File) -> io::Result<Self> {
        Self::with_data(scratch, Publisher::default())
    }

    fn with_data(scratch: &File, data: Publisher) -> io::Result<Self> {
        if !scratch.metadata()?.is_dir() {
            return Err(io::ErrorKind::NotADirectory.into());
        }
        Ok(Self {
            project: pins::allocate()?,
            folder: pins::allocate()?,
            data,
            policy: Arc::new(Mutex::new(Policy {
                generation: NonZeroU64::MIN,
                active: None,
                retired: false,
                issuer: Weak::new(),
            })),
        })
    }

    pub(super) fn publisher(&self) -> Publisher {
        self.data.clone()
    }

    pub(super) fn generation(&self) -> io::Result<NonZeroU64> {
        Ok(lock(&self.policy)?.generation)
    }

    fn retire(&self, expected: NonZeroU64) -> io::Result<io::Result<()>> {
        let mut policy = lock(&self.policy)?;
        if policy.generation != expected {
            return Err(denied("stale terminal retirement"));
        }
        policy.retired = true;
        let operation = match &policy.active {
            Some(s) => s.drain()?,
            None => Ok(()),
        };
        Ok(operation)
    }

    /// Close all admission, interrupt the endpoint and drain its server before
    /// committing a policy change. Generation does not wrap, even on exhaustion.
    #[cfg(test)]
    pub(super) fn advance(&self, expected: NonZeroU64) -> io::Result<NonZeroU64> {
        Self::rotate(&mut *lock(&self.policy)?, expected)
    }

    fn rotate(policy: &mut Policy, expected: NonZeroU64) -> io::Result<NonZeroU64> {
        if policy.retired || policy.generation != expected {
            return Err(denied("live-dir-v1: stale policy change"));
        }
        if let Some(s) = &policy.active {
            s.stop()?;
        }
        policy.active = None;
        let Some(next) = expected.checked_add(1) else {
            policy.retired = true;
            return Err(denied("live-dir-v1: policy exhausted"));
        };
        policy.generation = next;
        Ok(next)
    }

    /// Each trusted enrollment consumes a generation, including abandoned ones.
    /// Only the issuer task gets the authority. The capability conveyed to the
    /// authenticated launcher is the new private control socket, not the UUID.
    pub(super) fn issue(&self, run: SealRun, expected: NonZeroU64) -> io::Result<Issued> {
        let attempt = ReadAttempt::fresh(
            run,
            pins::identity(&self.project)?,
            pins::identity(&self.folder)?,
        );
        let mut policy = lock(&self.policy)?;
        if policy.generation != expected {
            return Err(denied("live-dir-v1: stale enrollment"));
        }
        if policy.issuer.upgrade().is_some() {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "previous enrollment control is still open",
            ));
        }
        let generation = Self::rotate(&mut policy, expected)?;
        let authority = Arc::new(HostAuthority {
            policy: Arc::downgrade(&self.policy),
            data: self.data.clone(),
            expected: attempt.clone(),
            generation,
            used: Mutex::new(false),
        });
        policy.issuer = Arc::downgrade(&authority);
        let (control, activation, task) = client::issue(authority)?;
        Ok((attempt, control, activation, task))
    }
}

impl Drop for Owner {
    fn drop(&mut self) {
        let mut policy = self.policy.lock().unwrap_or_else(|p| p.into_inner());
        policy.retired = true;
        if let Some(s) = policy.active.take() {
            let _ = s.stop();
        }
    }
}

impl HostAuthority {
    /// This instance is created for exactly one private launcher connection. Do
    /// not expose a general authority or construct one from the request frame.
    pub(super) fn authorize(&self, attempt: &ReadAttempt) -> io::Result<Lease> {
        let policy = self
            .policy
            .upgrade()
            .ok_or_else(|| denied("live-dir-v1: owner retired"))?;
        let mut policy = lock(&policy)?;
        let mut used = lock(&self.used)?;
        if *used
            || policy.retired
            || self.generation != policy.generation
            || policy.active.is_some()
        {
            return Err(denied("live-dir-v1: expired or consumed enrollment"));
        }
        if attempt.project != self.expected.project || attempt.folder != self.expected.folder {
            return Err(denied(
                "live-dir-v1: no verified publisher mount for requested directory pins",
            ));
        }
        if attempt != &self.expected {
            return Err(denied(
                "live-dir-v1: request differs from trusted run enrollment",
            ));
        }
        self.data.healthy()?;
        *used = true;
        let serving = lease::Serving::start(self.data.clone())?;
        policy.active = Some(serving.clone());
        Ok(Lease::new(
            ReadOffer {
                attempt: attempt.clone(),
                lease: Uuid::new_v4(),
                generation: self.generation,
            },
            serving,
        ))
    }
}
