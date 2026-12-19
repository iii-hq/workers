// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! `build()` validates configuration. The pinned VMM's placement callback runs
//! inside `enter()`, after the machine is constructed and before vCPUs resume.
//! Neither event is a guest receipt. Output is one fixed byte, never VMM text.
use super::VmStage;
use msb_krun::{BuildError, Error, VmBuilder};
use std::{
    fs::File,
    io::{self, Write},
    sync::{Arc, Mutex},
};

pub(in crate::cli::sealed_vm) const PLACED: u8 = b'X';

fn failure_byte(error: &Error) -> u8 {
    match error {
        Error::Build(BuildError::Krunfw(_)) => b'f',
        Error::Build(BuildError::GuestMemory(_)) => b'm',
        Error::Build(BuildError::DeviceRegistration(_)) => b'd',
        Error::Build(BuildError::Start(reason)) => {
            // This library version wraps its machine-builder enum in a string.
            // Classify only known prefixes; never forward the nested error.
            let detail = reason.strip_prefix("build_microvm: ").unwrap_or("");
            if detail.starts_with("GuestMemory") || detail.starts_with("KernelDoesNotFit(") {
                b'm'
            } else if detail.starts_with("CreateKvm") || detail.starts_with("Internal(") {
                b'k'
            } else if detail.starts_with("Register")
                || detail.starts_with("Attach")
                || detail.starts_with("OpenBlockDevice(")
                || detail.starts_with("CreateConsoleDevice(")
            {
                b'd'
            } else if !detail.is_empty() {
                b'b'
            } else {
                b'e'
            }
        }
        Error::Config(_) => b'c',
        Error::Io(_) | Error::Runtime(_) => b'e',
    }
}

#[cfg_attr(
    not(sealed_vmm_abi),
    allow(
        dead_code,
        reason = "R8: the macOS boot owner uses it once agent A brings the handoff"
    )
)]
pub(in crate::cli::sealed_vm) fn failure_stage(byte: u8) -> Option<VmStage> {
    Some(match byte {
        b'f' => VmStage::VmmFirmware,
        b'm' => VmStage::VmmMemory,
        b'd' => VmStage::VmmDevices,
        b'k' => VmStage::VmmMachineSetup,
        b'b' => VmStage::VmmMachineBuild,
        b'c' => VmStage::VmmConfiguration,
        b'e' => VmStage::VmmEntry,
        _ => return None,
    })
}

// There is only one OS descriptor in this slot. Take and close it before the
// placement callback returns; even a later VMM error cannot report a second byte.
fn finish(slot: &Mutex<Option<File>>, byte: u8) {
    if let Some(mut file) = slot.lock().unwrap_or_else(|e| e.into_inner()).take() {
        let _ = file.write_all(&[byte]); // No byte means unconfirmed, not success.
    }
}

/// Linux: build the VM, `B`, then enter it.
#[cfg(sealed_vmm_abi)]
pub(in crate::cli::sealed_vm) fn run(builder: VmBuilder, status: File) -> io::Result<()> {
    enter(
        build(builder).map_err(|_| io::Error::other("sealed VM build failed"))?,
        status,
    )
}

/// A failed `build()`: the fixed byte of its stage ([`failure_stage`]),
/// never the VMM's text. Linux writes nothing (the missing `B` is
/// [`VmStage::VmmBuild`]). macOS builds before Seatbelt, so it writes the
/// byte in the `F` slot, where the boot owner reads its stage.
pub(in crate::cli::sealed_vm) struct BuildFailed(
    #[cfg_attr(
        not(sealed_hvf),
        allow(dead_code, reason = "Linux writes no byte for a failed build")
    )]
    pub(in crate::cli::sealed_vm) u8,
);

/// A built VM whose placement byte is armed but has no pipe yet.
pub(in crate::cli::sealed_vm) struct Built {
    vm: msb_krun::Vm,
    slot: Arc<Mutex<Option<File>>>,
}

/// `build()`: configuration checks; msb_krun opens the disk here.
pub(in crate::cli::sealed_vm) fn build(builder: VmBuilder) -> Result<Built, BuildFailed> {
    let slot = Arc::new(Mutex::new(None));
    let placed = Arc::clone(&slot);
    let vm = builder
        .on_placement(move |_| finish(&placed, PLACED))
        .build()
        .map_err(|e| BuildFailed(failure_byte(&e)))?;
    Ok(Built { vm, slot })
}

/// `B`, then `enter()`: the placement byte, or the failure byte, is the
/// last one on `status`.
pub(in crate::cli::sealed_vm) fn enter(built: Built, mut status: File) -> io::Result<()> {
    let Built { vm, slot } = built;
    status.write_all(b"B")?;
    *slot
        .lock()
        .map_err(|_| io::Error::other("private boot status unavailable"))? = Some(status);
    let Err(error) = vm.enter();
    finish(&slot, failure_byte(&error));
    Err(io::Error::other("sealed VM enter failed"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::Read,
        os::{fd::OwnedFd, unix::net::UnixStream},
        time::Duration,
    };

    #[test]
    fn only_one_fixed_byte_can_escape_even_when_entry_returns_after_placement() {
        for (error, expected) in [
            (
                BuildError::Krunfw("private path".into()),
                VmStage::VmmFirmware,
            ),
            (
                BuildError::Start("build_microvm: Internal(private value)".into()),
                VmStage::VmmMachineSetup,
            ),
            (
                BuildError::Start("build_microvm: unknown private field".into()),
                VmStage::VmmMachineBuild,
            ),
            (BuildError::Start("private text".into()), VmStage::VmmEntry),
        ] {
            let byte = failure_byte(&Error::Build(error));
            assert_eq!(failure_stage(byte), Some(expected));
            for first in [PLACED, byte] {
                let (w, mut r) = UnixStream::pair().unwrap();
                r.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
                let slot = Mutex::new(Some(File::from(OwnedFd::from(w))));
                finish(&slot, first);
                finish(&slot, byte);
                let mut read = Vec::new();
                r.read_to_end(&mut read).unwrap();
                assert_eq!(read, [first]);
            }
        }
    }
}
