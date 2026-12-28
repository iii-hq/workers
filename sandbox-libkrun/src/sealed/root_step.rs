//! The typed refusal of a sealed start on a host that restricts user
//! namespaces when the signed door cannot run its payload (`sealed::door`
//! decides; the root step is `sudo <adapter folder>/iii-door install`).
//!
//! ```text
//! door::start(role) ── Err(DoorUnready) ──> refused() ──> RootStep(<reason>) (S300; private hint 18)
//! refusal(io::Error) ── the RootStep inside it, else None
//! ```
use crate::sealed::control::StartupFailure;
use std::io;

/// The typed refusal of a boot owner on a restricting host when the signed
/// door cannot run its payload (S300, with the reason `adapter::info` gives).
pub(crate) fn refused(unready: crate::sealed::door::DoorUnready) -> io::Error {
    io::Error::other(StartupFailure::RootStep(unready.into()))
}

/// The typed refusal inside an I/O error, if it is one.
pub(crate) fn refusal(error: &io::Error) -> Option<StartupFailure> {
    error
        .get_ref()
        .and_then(|e| e.downcast_ref::<StartupFailure>())
        .copied()
        .filter(|f| matches!(f, StartupFailure::RootStep(_)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_root_step_refusal_is_recovered_from_an_io_error() {
        use crate::sealed::{control::RootStepReason, door::DoorUnready};
        let refused = refused(DoorUnready::KeyNotTrusted);
        let typed = StartupFailure::RootStep(RootStepReason::KeyNotTrusted);
        assert_eq!(refusal(&refused), Some(typed));
        assert_eq!(refusal(&io::Error::other(StartupFailure::Network)), None);
        assert_eq!(refusal(&io::Error::other("private text")), None);
        assert_eq!(refusal(&io::Error::from(io::ErrorKind::Unsupported)), None);
        assert!(
            refused
                .to_string()
                .starts_with("this host restricts unprivileged user namespaces: root step needed again: the door does not trust this adapter's key: sudo "),
            "{refused}"
        );
    }
}
