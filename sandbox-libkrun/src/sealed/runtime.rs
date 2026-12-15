// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! An installed backend owns its child, the private init gate, network, and file grants.
//! Drop must initiate teardown even during startup or while release is ambiguous. An
//! independent waiter, not receipt delivery, is responsible for reaping the process.

use std::io;

use crate::wire::SealBoundary;

#[async_trait::async_trait]
pub(crate) trait InstalledBackend: Send {
    /// Creation is allowed only after the trusted backend and its init confirm actual
    /// enforcement. Merely selecting a boundary is not sufficient to implement this.
    fn boundary(&self) -> SealBoundary;
    /// Release the trusted init gate for this run and wait for its acknowledgment.
    async fn release(&mut self) -> io::Result<()>;
    /// Includes relay and boundary liveness. Failure is terminal, never a clean receipt.
    async fn wait(&mut self) -> io::Result<()>;
}
