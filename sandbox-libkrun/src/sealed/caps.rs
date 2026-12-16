// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Grant caps of one sealed run. `adapter::info` advertises them; Compose
//! refuses a seal above them, and the adapter refuses it again before any
//! pin, reservation or process. One run can mix folders and exact files.
use crate::wire::{SealLimits, SealMount, SealMountKind};
pub(crate) use iii_supervisor::sealed_gate::{MAX_EXACT_FILES, MAX_FOLDERS};

/// `adapter::info.seal_limits`: `{"files":1024,"folders":32,"mixed":true}`.
#[allow(dead_code)] // TODO(integration): adapter::info advertises it.
pub(crate) const LIMITS: SealLimits = SealLimits {
    files: MAX_EXACT_FILES as u32,
    folders: MAX_FOLDERS as u32,
    mixed: true,
};

/// The adapter's refusal of a seal above its caps.
pub(crate) const SEAL_MOUNT_CAPS: &str =
    "sealed mounts exceed this adapter's caps: at most 1024 exact files and 32 read-only folders";

/// Whether `mounts` has at most `MAX_EXACT_FILES` files and `MAX_FOLDERS` folders.
pub(crate) fn within(mounts: &[SealMount]) -> bool {
    let folders = mounts
        .iter()
        .filter(|m| m.kind == SealMountKind::Directory)
        .count();
    folders <= MAX_FOLDERS && mounts.len() - folders <= MAX_EXACT_FILES
}

#[cfg(test)]
mod tests {
    use super::*;
    fn mounts(kind: SealMountKind, n: usize) -> Vec<SealMount> {
        (0..n)
            .map(|i| SealMount {
                host_path: format!("/p/{i}"),
                guest_path: format!("/g/{i}"),
                kind,
                read_only: true,
            })
            .collect()
    }
    #[test]
    fn caps_count_files_and_folders_apart() {
        let files = |n| mounts(SealMountKind::File, n);
        let folders = |n| mounts(SealMountKind::Directory, n);
        assert!(within(&[]));
        assert!(within(&files(MAX_EXACT_FILES)));
        assert!(!within(&files(MAX_EXACT_FILES + 1)));
        assert!(within(&folders(MAX_FOLDERS)));
        assert!(!within(&folders(MAX_FOLDERS + 1)));
        let mixed = [folders(MAX_FOLDERS), files(MAX_EXACT_FILES)].concat();
        assert!(within(&mixed));
        assert!(SEAL_MOUNT_CAPS.contains(&MAX_EXACT_FILES.to_string()));
        assert!(SEAL_MOUNT_CAPS.contains(&MAX_FOLDERS.to_string()));
    }
    #[test]
    fn limits_have_the_contract_json() {
        assert_eq!(
            serde_json::to_value(LIMITS).unwrap(),
            serde_json::json!({"files": 1024, "folders": 32, "mixed": true})
        );
    }
}
