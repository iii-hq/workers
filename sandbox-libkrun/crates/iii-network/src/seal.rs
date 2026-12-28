// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0;
// you may not use this file except in compliance with the Elastic License 2.0.
// This software is patent protected. We welcome discussions - reach out at team@iii.dev
// See LICENSE and PATENTS files for details.

//! The network part of a managed worker seal. Both VM and jail backends use the
//! same stack. The policy is immutable for a run; this is separate from the
//! mutable policy used by ephemeral `sandbox::network::set`.

mod journal;
mod policy;
mod resolve;

pub use journal::{SealBreach, SealEvent, SealEventPage, SealJournal, SealRun};
pub use policy::{CompileError, DestinationFault, SealDestination, SealPolicy};
pub use resolve::lookup;

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;

/// Prepared before attaching a guest backend. The owner retains the journal to
/// receive notifications and reconcile its cursor for this particular run.
pub struct SealedNetwork {
    policy: SealPolicy,
    journal: Arc<SealJournal>,
}

impl SealedNetwork {
    pub fn new(policy: SealPolicy, journal: Arc<SealJournal>) -> Self {
        Self { policy, journal }
    }

    pub(crate) fn is_healthy(&self) -> bool {
        self.journal.is_healthy()
    }

    /// Locally produced guest address, never an untrusted DNS query forwarded to the host.
    pub fn dns_a(&self, name: &str) -> Option<Ipv4Addr> {
        self.policy.dns_a(name)
    }

    /// Exact host-side destination for this flow. A denied connection never creates a relay.
    pub(crate) fn route(&self, dst: SocketAddr, gateway: Ipv4Addr) -> Option<SocketAddr> {
        if !self.is_healthy() {
            return None;
        }
        match self.policy.route(dst, gateway) {
            Ok(peer) => Some(peer),
            Err(host) => {
                self.journal.record_refusal(&host, dst.port());
                None
            }
        }
    }
}
