// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! One private manager connection, one run. Only the trusted launcher's
//! inherited pairs reach it (`inheritance`).

use std::io;
use std::time::{Duration, Instant};

mod frame;
mod inheritance;
mod manager;
mod transfer;
pub(crate) use transfer::check_pair as check_view_socket;

pub(super) const HANDSHAKE: Duration = Duration::from_secs(5);

/// Dedicated, single-use manager child. No tracing, engine, config or runtime
/// before the start frame.
pub(crate) fn run_inherited() -> io::Result<()> {
    let inheritance::Inherited { admin, delivery } = inheritance::Inherited::take()?;
    let start = frame::read(&admin, Instant::now() + HANDSHAKE)?;
    manager::run(start, admin, delivery)
}
