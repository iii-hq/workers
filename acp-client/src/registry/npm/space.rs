//! How much npm puts on the disk. What comes over the network says little
//! about it: a small package can hold a file of any size.

use std::path::{Path, PathBuf};
use std::time::Duration;

use tokio::task::{JoinHandle, spawn_blocking};
use tokio::time::Instant;

use crate::registry::unpack::Limits;

/// Between two looks: one goes through every file.
const PAUSE: Duration = Duration::from_millis(500);

pub(super) struct Space {
    root: PathBuf,
    limits: Limits,
    look: Option<JoinHandle<bool>>,
    next: Instant,
}

impl Space {
    pub(super) fn new(root: &Path, limits: Limits) -> Self {
        Self {
            root: root.to_path_buf(),
            limits,
            look: None,
            next: Instant::now(),
        }
    }

    /// Whether the last look found more than the limits allow. Doesn't wait
    /// for the one that runs.
    pub(super) async fn is_over(&mut self) -> bool {
        match self.look.take() {
            Some(look) if look.is_finished() => {
                self.next = Instant::now() + PAUSE;
                return look.await.unwrap_or(false);
            }
            None if Instant::now() >= self.next => self.look = Some(self.begin()),
            running => self.look = running,
        }
        false
    }

    /// Looks once more, after the last file.
    pub(super) async fn is_over_now(&self) -> bool {
        self.begin().await.unwrap_or(false)
    }

    fn begin(&self) -> JoinHandle<bool> {
        let (root, limits) = (self.root.clone(), self.limits);
        spawn_blocking(move || is_over(root, limits))
    }
}

/// Whether the files in `root` are more, or larger together, than `limits`.
/// What goes meanwhile, or can't be read, doesn't count.
fn is_over(root: PathBuf, limits: Limits) -> bool {
    let (mut bytes, mut entries) = (0_u64, 0);
    let mut folders = vec![root];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            // Of a link itself, never of what it leads to.
            let Ok(about) = entry.metadata() else {
                continue;
            };
            if about.is_dir() {
                folders.push(entry.path());
            }
            entries += 1;
            bytes = bytes.saturating_add(about.len());
            if bytes > limits.bytes || entries > limits.entries {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_in_all_folders_count() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("a/b")).unwrap();
        std::fs::write(dir.path().join("a/b/file"), vec![0; 5_000_000]).unwrap();
        let over = |bytes, entries| {
            let limits = Limits {
                bytes,
                entries,
                ..Limits::default()
            };
            is_over(dir.path().to_path_buf(), limits)
        };
        assert!(!over(10_000_000, 3));
        assert!(over(4_999_999, 3));
        assert!(over(10_000_000, 2));
    }
}
