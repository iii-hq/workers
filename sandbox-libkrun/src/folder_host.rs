// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Protocol internal to the iii host component and its adapter, not worker API.
//! These identifiers correlate messages on a *separately authenticated* channel.
//! They never establish host eligibility, authenticate the issuer, or grant access.

pub(crate) mod client;
pub(crate) mod service;
mod store;
pub(crate) use store::publisher::{MODE as PUBLISHER_MODE, serve as serve_publisher};

use std::io;
use std::num::NonZeroU64;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::wire::SealRun;

/// Identity read from a live pin in the adapter's trusted mount namespace.
/// Keep the pin throughout admission: a remembered inode is not a grant.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PinId {
    pub(crate) device: u64,
    pub(crate) inode: u64,
    pub(crate) mount: NonZeroU64,
}

impl PinId {
    /// Corroborate a live object, never a grant in its own right. Using one kernel
    /// ID space on both ends is required for independently opened directory pins.
    pub(crate) fn from_pin(pin: &std::fs::File) -> io::Result<Self> {
        use std::os::fd::AsRawFd;
        let mask = libc::STATX_INO | libc::STATX_MNT_ID_UNIQUE;
        let mut out = std::mem::MaybeUninit::uninit();
        // SAFETY: pin and output live through statx; AT_EMPTY_PATH queries the fd itself.
        if unsafe {
            libc::statx(
                pin.as_raw_fd(),
                c"".as_ptr(),
                libc::AT_EMPTY_PATH,
                mask,
                out.as_mut_ptr(),
            )
        } != 0
        {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: statx succeeded; require all fields before using the result.
        let stat = unsafe { out.assume_init() };
        if stat.stx_mask & mask != mask {
            return Err(io::ErrorKind::Unsupported.into());
        }
        Ok(Self {
            device: libc::makedev(stat.stx_dev_major, stat.stx_dev_minor),
            inode: stat.stx_ino,
            mount: NonZeroU64::new(stat.stx_mnt_id).ok_or(io::ErrorKind::Unsupported)?,
        })
    }
}

/// The only requested operation in this protocol version: read regular direct children.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReadAttempt {
    pub(crate) run: SealRun,
    pub(crate) project: PinId,
    pub(crate) folder: PinId,
    challenge: Uuid,
}

impl ReadAttempt {
    pub(crate) fn fresh(run: SealRun, project: PinId, folder: PinId) -> Self {
        Self {
            run,
            project,
            folder,
            challenge: Uuid::new_v4(),
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReadOffer {
    pub(crate) attempt: ReadAttempt,
    pub(crate) lease: Uuid,
    pub(crate) generation: NonZeroU64,
}

impl ReadOffer {
    /// Only correlation. A successful check still requires verified host ownership,
    /// a live revocation channel and a mediated view; never pass a raw directory.
    pub(crate) fn check_attempt(&self, expected: &ReadAttempt) -> io::Result<()> {
        if &self.attempt != expected || self.lease.is_nil() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "folder authorization does not match this request",
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offers_cannot_be_reused_for_another_folder_run_or_attempt() {
        let run = SealRun {
            vm_id: "orders".into(),
            instance: 3.try_into().unwrap(),
            seal_id: "00000000000040008000000000000001"
                .to_owned()
                .try_into()
                .unwrap(),
        };
        let pin = PinId {
            device: 1,
            inode: 10,
            mount: 2.try_into().unwrap(),
        };
        let folder = PinId { inode: 11, ..pin };
        let a = ReadAttempt::fresh(run.clone(), pin, folder);
        let mut offer = ReadOffer {
            attempt: a.clone(),
            lease: Uuid::new_v4(),
            generation: 1.try_into().unwrap(),
        };
        assert!(offer.check_attempt(&a).is_ok());
        assert!(
            offer
                .check_attempt(&ReadAttempt::fresh(run, pin, folder))
                .is_err()
        );
        let mut wrong = a.clone();
        wrong.folder.inode += 1;
        assert!(offer.check_attempt(&wrong).is_err());
        let mut wrong = a.clone();
        wrong.run.instance = 4.try_into().unwrap();
        assert!(offer.check_attempt(&wrong).is_err());
        offer.lease = Uuid::nil();
        assert!(offer.check_attempt(&a).is_err());
    }
}
