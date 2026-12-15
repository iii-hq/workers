//! Revocation orders policy changes against in-flight broker operations. This
//! is a lifecycle guard around verified authority, not evidence of host control.

use super::NamespaceAuthority;
use std::fs::File;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock, RwLockReadGuard};

#[derive(Default)]
struct State {
    revoked: AtomicBool,
    operations: RwLock<()>,
}

/// Kept on the trusted side only. A policy-changing owner closes admission
/// and drains earlier operations *before* performing the change. A retired
/// grant cannot be reopened: admitting a new grant requires a fresh proof.
#[derive(Clone)]
pub(crate) struct Revoker(Arc<State>);

impl Revoker {
    pub(crate) fn revoke(&self) {
        self.0.revoked.store(true, Ordering::SeqCst);
        // Even after poisoning: acquire the exclusive lock and drain all
        // operations. Never clear the revoked bit.
        drop(self.0.operations.write().unwrap_or_else(|e| e.into_inner()));
    }
}

pub(crate) struct Revocable<A> {
    authority: A,
    state: Arc<State>,
}

impl<A: NamespaceAuthority> Revocable<A> {
    pub(crate) fn new(authority: A) -> (Self, Revoker) {
        let state = Arc::new(State::default());
        (
            Self {
                authority,
                state: state.clone(),
            },
            Revoker(state),
        )
    }
}

struct Permit<'a, G> {
    // Drop the host authority guard before releasing the operation barrier.
    pins: G,
    _operation: RwLockReadGuard<'a, ()>,
}

impl<G: AsRef<[File]>> AsRef<[File]> for Permit<'_, G> {
    fn as_ref(&self) -> &[File] {
        self.pins.as_ref()
    }
}

impl<A: NamespaceAuthority> NamespaceAuthority for Revocable<A> {
    fn enter(&self, root: &File) -> io::Result<impl AsRef<[File]> + '_> {
        let check = || -> io::Result<()> {
            if self.state.revoked.load(Ordering::SeqCst) {
                Err(io::ErrorKind::PermissionDenied.into())
            } else {
                Ok(())
            }
        };
        check()?;
        let operation = self
            .state
            .operations
            .read()
            .map_err(|_| io::ErrorKind::PermissionDenied)?;
        check()?;
        Ok(Permit {
            pins: self.authority.enter(root)?,
            _operation: operation,
        })
    }
}
