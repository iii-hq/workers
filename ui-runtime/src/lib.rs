//! `ui-runtime`: runs workers' native-UI scripts on the engine for the iii app (the app's
//! projects/worker-ui-on-engine). The VM is the app's own, vendored byte for byte ([`quickjs`], `vendor/`); the
//! loop around it is the port of the app's `WorkerVm` ([`vm`]); [`runtime`] keeps one VM per app view, opened,
//! fed and closed through the `ui-runtime::*` functions ([`functions`]), and streams each VM's batches, logs,
//! memory samples and failure through the observed `ui-runtime::on-vm-event` ([`events`]).

pub mod bundle;
pub mod events;
pub mod ffi;
pub mod functions;
pub mod limits;
pub mod queue;
pub mod quickjs;
pub mod runtime;
pub mod skim;
pub mod vm;

use sha2::{Digest, Sha256};

/// sha256 of `bytes`, lower-case hex (a bundle's `hash`, the bytecode cache's key).
pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
