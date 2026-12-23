//! How much memory the engine's computer has left, for somebody about to
//! choose a model that takes some.

use sysinfo::{MemoryRefreshKind, System};

/// Bytes a program could take now without the computer running short. A
/// container's own limit counts. `None` when the system does not say.
pub fn free() -> Option<u64> {
    let mut system = System::new();
    system.refresh_memory_specifics(MemoryRefreshKind::nothing().with_ram());
    let free = system.available_memory();
    let limited = system.cgroup_limits().map(|limits| limits.free_memory);
    Some(limited.map_or(free, |limit| free.min(limit))).filter(|free| *free > 0)
}

/// Memory a model takes while in use, on the processor: what this worker grew
/// by with it loaded and one sentence written (`README.md`, "Memory"). Only
/// what was measured is here.
pub fn taken_by(model: &str) -> Option<u64> {
    MEASURED
        .iter()
        .find(|(id, _)| *id == model)
        .map(|(_, megabytes)| megabytes * 1_000_000)
}

const MEASURED: [(&str, u64); 5] = [
    ("parakeet-tdt-0.6b-v3", 1_090),
    ("parakeet-tdt-0.6b-v2", 1_080),
    ("whisper-base", 390),
    ("whisper-tiny", 250),
    ("zipformer-en-20m", 90),
];

/// `1.2 GB`, `640 MB`.
pub fn said(bytes: u64) -> String {
    if bytes < 995_000_000 {
        format!("{} MB", bytes.div_ceil(1_000_000))
    } else {
        format!("{:.1} GB", bytes as f64 / 1e9)
    }
}

/// The sentence for a model that takes more than there is.
pub fn note(takes: u64, free: u64) -> Option<String> {
    (takes > free).then(|| {
        format!(
            "Needs about {} of memory; the engine's computer has {} free.",
            said(takes),
            said(free)
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_small_computer_is_told_before_the_choice() {
        assert_eq!(
            note(1_240_000_000, 912_000_000).as_deref(),
            Some("Needs about 1.2 GB of memory; the engine's computer has 912 MB free.")
        );
        assert_eq!(note(1_240_000_000, 1_240_000_000), None);
        assert_eq!(said(999_999_999), "1.0 GB");
    }

    #[test]
    fn this_computer_says_what_it_has() {
        assert!(free().is_some_and(|bytes| bytes > 1_000_000));
    }
}
