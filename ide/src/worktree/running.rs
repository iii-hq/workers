//! What still runs in a worktree. Without its folder a build or a server
//! breaks half-way, and what it writes is lost.

use std::path::{Path, PathBuf};

use super::list::real;
use super::processes::{Runs, runs_in};
use super::remove::Order;
use crate::jobs;

/// As the rest of a sentence that starts with "it". `folder` is the
/// worktree's, as [`real`] gives it, and `place` where it is at the moment.
pub async fn running(folder: &Path, place: &Path, order: &Order<'_>) -> Option<String> {
    // These know the folder by the name it had when they started.
    let inside = |dir: &PathBuf| real(dir).starts_with(folder);
    if jobs::live_folders().await.iter().any(inside) {
        return Some("has a background job running in it".into());
    }
    if let Some(terminals) = order.terminals
        && terminals.live_folders().await.iter().any(inside)
    {
        return Some("has a terminal open in it".into());
    }
    said(runs_in(place), order.nobody_there)
}

fn said(runs: Runs, nobody_there: bool) -> Option<String> {
    match runs {
        Runs::Nobody => None,
        Runs::In(process) => Some(format!("has a process running in it, {process}")),
        Runs::Unknown if nobody_there => None,
        Runs::Unknown => {
            Some("may still be worked in: this system does not tell what runs there".into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Also on the systems these tests run on, which do tell.
    #[test]
    fn not_knowing_keeps_it_unless_the_caller_says_nobody_is_there() {
        let why = said(Runs::Unknown, false).unwrap();
        assert!(why.starts_with("may still be worked in"), "{why}");
        assert_eq!(said(Runs::Unknown, true), None);
        // Saying so does not count against what is seen.
        assert!(said(Runs::In("vite".into()), true).is_some());
    }
}
