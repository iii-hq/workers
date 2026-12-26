//! The embedded launcher on a host that needs no door: the adapter's sealed
//! memfd of `JAIL_BYTES` (`sealed::door::jail_image`), executed by
//! descriptor, not a path looked up twice. A host that restricts user
//! namespaces runs the same memfd through the signed door instead
//! (`sealed::door::start`).
use super::unsupported;
use std::{io, os::fd::BorrowedFd};

pub(super) fn trusted() -> io::Result<BorrowedFd<'static>> {
    if iii_filesystem::init::JAIL_BYTES.is_empty() {
        return Err(unsupported(
            "build does not embed a matching managed iii-jail",
        ));
    }
    crate::sealed::door::jail_image()
        .map(|(image, _)| image)
        .map_err(|e| unsupported(format!("cannot pin embedded launcher: {e}")))
}
