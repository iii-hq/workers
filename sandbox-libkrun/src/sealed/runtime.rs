// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! An installed backend owns its child, the private init gate, network, and file grants.
//! Drop must initiate teardown even during startup or while release is ambiguous. An
//! independent waiter, not receipt delivery, is responsible for reaping the process.

use std::io;
use std::num::NonZeroU8;
use std::process::ExitStatus;

use crate::wire::SealBoundary;

/// A backend process (the VMM, or the jail's launcher) that exited by itself
/// with a non-zero code: the workload's, which PID 1 passes on (128 + the
/// signal that ended it). The boot owner sends its end record of it, then
/// exits with it, so the operator sees it; without that record it is no
/// orderly end.
#[derive(Debug, thiserror::Error)]
#[error("{what}")]
struct Exited {
    code: NonZeroU8,
    what: String,
}

/// `what`, keeping `status`'s exit code when it is one in 1..=255. A signal
/// keeps none: it can be this boot owner's own kill.
pub(crate) fn exited(status: ExitStatus, what: impl Into<String>) -> io::Error {
    let what = what.into();
    match status
        .code()
        .and_then(|code| u8::try_from(code).ok())
        .and_then(NonZeroU8::new)
    {
        Some(code) => io::Error::other(Exited { code, what }),
        None => io::Error::other(what),
    }
}

/// The exit code that [`exited`] kept in `error`.
pub(crate) fn exit_code(error: &io::Error) -> Option<NonZeroU8> {
    let exited = error.get_ref()?.downcast_ref::<Exited>()?;
    Some(exited.code)
}

#[async_trait::async_trait]
pub(crate) trait InstalledBackend: Send {
    /// Creation is allowed only after the trusted backend and its init confirm actual
    /// enforcement. Merely selecting a boundary is not sufficient to implement this.
    fn boundary(&self) -> SealBoundary;
    /// Release the trusted init gate for this run and wait for its acknowledgment.
    async fn release(&mut self) -> io::Result<()>;
    /// Includes relay and boundary liveness. Failure is terminal, never a clean receipt.
    /// A failure made by [`exited`] keeps the workload's exit code.
    async fn wait(&mut self) -> io::Result<()>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::ExitStatusExt;

    #[test]
    fn only_a_code_in_1_to_255_is_kept_and_the_text_stays() {
        for (raw, code) in [
            (3 << 8, Some(3)),
            (137 << 8, Some(137)),
            (255 << 8, Some(255)),
            (0, None),
            (libc::SIGKILL, None),
        ] {
            let error = exited(ExitStatus::from_raw(raw), "sealed VMM failed");
            assert_eq!(exit_code(&error).map(NonZeroU8::get), code, "{raw}");
            assert_eq!(error.to_string(), "sealed VMM failed");
        }
        assert_eq!(exit_code(&io::Error::other("sealed VMM failed")), None);
    }
}
