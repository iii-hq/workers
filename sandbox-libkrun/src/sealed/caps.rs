// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! R7 rev 3: no product cap on files, folders or sizes. The host is the
//! limit: a run the host cannot serve is refused with a typed error (for
//! example `exact_file::reserve_descriptors`).
use crate::wire::SealLimits;
// TODO(A, B, C): remove every use of these two; they are not caps any more.
#[allow(unused_imports)]
pub(crate) use iii_supervisor::sealed_gate::{MAX_EXACT_FILES, MAX_FOLDERS};

/// `adapter::info.seal_limits`, exactly
/// `{"files":null,"folders":null,"mixed":true,"writable_folders":true}`.
/// TODO(B): emit it only once every grant kind boots.
pub(crate) const LIMITS: SealLimits = SealLimits {
    files: None,
    folders: None,
    mixed: true,
    writable_folders: true,
};

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn limits_have_the_contract_json() {
        assert_eq!(
            serde_json::to_value(LIMITS).unwrap(),
            serde_json::json!({"files": null, "folders": null, "mixed": true, "writable_folders": true})
        );
        let old: SealLimits = serde_json::from_value(serde_json::json!({"mixed": false})).unwrap();
        assert_eq!(
            (old.files, old.folders, old.writable_folders),
            (None, None, false)
        );
    }
}
