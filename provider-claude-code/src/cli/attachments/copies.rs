//! When the saved copies of attachments go. The scratchpads are under `/tmp`,
//! which some computers keep in memory, and a copy may have 200 MiB. The
//! originals stay in session-manager. The rule is acp-client's
//! (`acp-client/src/uploads.rs`).
//!
//! Only files named as [`Worker::save_attachment`] names them go, from the
//! folders it saves to: the state folder's, and the scratchpads of the
//! conversations this worker follows. Other sessions' scratchpads are beside
//! those, so none is looked for. A folder stays when it is empty: a file may
//! be on its way to it.

use std::cmp::Reverse;
use std::collections::BTreeSet;
use std::io::ErrorKind;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;

use crate::cli::worker::Worker;

/// How long a copy is kept.
const KEEP_FOR: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// How long a file that a cut-short download left is kept.
const PART_KEPT_FOR: Duration = Duration::from_secs(60 * 60);

/// What the copies may add up to; past it the oldest go.
const BUDGET: u64 = 1024 * 1024 * 1024;

/// Copies written this recently stay, past the budget too: a turn may still
/// read them, first of all the one whose message was just saved.
const RECENT: Duration = Duration::from_secs(24 * 60 * 60);

struct Copy {
    path: PathBuf,
    size: u64,
    age: Duration,
    kept_for: Duration,
}

impl Worker {
    /// Removes the copies past their time, on a thread of its own: no turn
    /// waits for it.
    pub(super) fn sweep_copies(&self) {
        let ids: Vec<String> = self.world().sessions.keys().cloned().collect();
        // A sub-agent has its conversation's scratchpad: each counts once.
        let scratchpads: BTreeSet<PathBuf> = ids
            .iter()
            .filter_map(|id| self.chat_attachments_dir(id))
            .collect();
        let config = self.config.clone();
        tokio::task::spawn_blocking(move || {
            let claude_tmp = config.claude_tmp();
            let above = claude_tmp.parent().unwrap_or(&claude_tmp);
            let mut folders: Vec<PathBuf> = scratchpads
                .into_iter()
                .filter(|folder| is_ours(above, folder))
                .collect();
            let saved = config.attach_dir();
            let conversations = std::fs::read_dir(&saved).into_iter().flatten().flatten();
            folders.extend(
                conversations
                    .map(|entry| entry.path())
                    .filter(|folder| is_ours(&config.state_dir, folder)),
            );
            sweep(&folders, BUDGET);
        });
    }
}

/// Every level of `folder` below `root` is a real folder of this user, none a
/// symbolic link.
fn is_ours(root: &Path, folder: &Path) -> bool {
    // SAFETY: getuid has no preconditions and cannot fail.
    let uid = unsafe { libc::getuid() };
    folder
        .ancestors()
        .take_while(|level| *level != root)
        .all(|level| {
            level
                .symlink_metadata()
                .is_ok_and(|meta| meta.is_dir() && meta.uid() == uid)
        })
}

/// How long a file with this name is kept; `None` when it is not one of ours.
fn kept_for(name: &str) -> Option<Duration> {
    static COPY: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[0-9]{13}-[0-9a-f]{4}-.").unwrap());
    static PART: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^\.[0-9]{13}-[0-9a-f]{16}\.part$").unwrap());
    if COPY.is_match(name) {
        Some(KEEP_FOR)
    } else {
        PART.is_match(name).then_some(PART_KEPT_FOR)
    }
}

fn copies(folder: &Path) -> Vec<Copy> {
    let entries = match std::fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) => {
            tracing::warn!(%error, "the saved attachments could not be listed");
            return Vec::new();
        }
    };
    let copy = |entry: std::fs::DirEntry| {
        let kept_for = kept_for(entry.file_name().to_str()?)?;
        // Of a symbolic link, this is the link's own.
        let meta = entry.metadata().ok().filter(|meta| meta.is_file())?;
        Some(Copy {
            path: entry.path(),
            size: meta.len(),
            age: meta.modified().ok()?.elapsed().unwrap_or_default(),
            kept_for,
        })
    };
    entries.flatten().filter_map(copy).collect()
}

/// Removes what is past its time in `folders`, then the oldest while the rest
/// adds up to more than `budget` bytes.
fn sweep(folders: &[PathBuf], budget: u64) {
    let mut copies: Vec<Copy> = folders.iter().flat_map(|folder| copies(folder)).collect();
    copies.retain(|copy| copy.age <= copy.kept_for || !remove(&copy.path));
    copies.sort_by_key(|copy| Reverse(copy.age));
    let mut total: u64 = copies.iter().map(|copy| copy.size).sum();
    for copy in copies.iter().filter(|copy| copy.age > RECENT) {
        if total <= budget {
            break;
        }
        if remove(&copy.path) {
            total -= copy.size;
        }
    }
}

/// Whether `path` is gone: another message's sweep may have been first.
fn remove(path: &Path) -> bool {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != ErrorKind::NotFound => {
            tracing::warn!(%error, "an old copy of an attachment could not be removed");
            false
        }
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::sess::Sess;
    use crate::cli::worker::tests_support;
    use std::os::unix::fs::symlink;
    use std::time::SystemTime;

    const MIB: u64 = 1024 * 1024;
    const HOUR: Duration = Duration::from_secs(60 * 60);
    const DAY: Duration = Duration::from_secs(24 * 60 * 60);

    /// A file of `size` bytes last written `age` ago (its bytes take no room).
    fn file(folder: &Path, name: &str, size: u64, age: Duration) -> PathBuf {
        std::fs::create_dir_all(folder).unwrap();
        let path = folder.join(name);
        let file = std::fs::File::create(&path).unwrap();
        file.set_len(size).unwrap();
        file.set_modified(SystemTime::now() - age).unwrap();
        path
    }

    fn copy(folder: &Path, name: &str, size: u64, age: Duration) -> PathBuf {
        file(folder, &format!("1798409645034-b70b-{name}"), size, age)
    }

    /// A symbolic link to `target`, itself as old as `age`.
    fn link(target: &Path, path: PathBuf, age: Duration) -> PathBuf {
        symlink(target, &path).unwrap();
        let at = (SystemTime::now() - age)
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap();
        let at = libc::timespec {
            tv_sec: at.as_secs() as libc::time_t,
            tv_nsec: 0,
        };
        let name = std::ffi::CString::new(path.to_str().unwrap()).unwrap();
        let itself = libc::AT_SYMLINK_NOFOLLOW;
        // SAFETY: the name and the two times outlive the call.
        let set =
            unsafe { libc::utimensat(libc::AT_FDCWD, name.as_ptr(), [at, at].as_ptr(), itself) };
        assert_eq!(set, 0);
        path
    }

    fn there(files: &[PathBuf]) -> Vec<bool> {
        files.iter().map(|f| f.symlink_metadata().is_ok()).collect()
    }

    #[test]
    fn a_copy_goes_after_a_week_and_a_cut_short_download_after_an_hour() {
        let dir = tempfile::tempdir().unwrap();
        let part = |hex: &str, age| {
            let name = format!(".1798409645034-{hex}.part");
            file(dir.path(), &name, 1, age)
        };
        let files = [
            copy(dir.path(), "old.pdf", 1, 7 * DAY + HOUR),
            copy(dir.path(), "new.pdf", 1, 7 * DAY - HOUR),
            part("0123456789abcdef", HOUR * 2),
            part("fedcba9876543210", HOUR / 2),
        ];
        sweep(&[dir.path().into()], BUDGET);
        assert_eq!(there(&files), [false, true, false, true]);
    }

    #[test]
    fn past_the_budget_the_oldest_go_from_any_folder_but_none_of_the_last_day() {
        let dir = tempfile::tempdir().unwrap();
        let folders = [dir.path().join("a"), dir.path().join("b")];
        let files = [
            copy(&folders[0], "3", 40, 3 * DAY),
            copy(&folders[1], "4", 40, 4 * DAY),
            copy(&folders[1], "2", 40, 2 * DAY),
            copy(&folders[0], "today", 40, DAY - HOUR),
            // The message at hand's.
            copy(&folders[1], "now", 40, Duration::ZERO),
        ];
        sweep(&folders, 200);
        assert_eq!(there(&files), [true, true, true, true, true]);
        sweep(&folders, 140);
        assert_eq!(there(&files), [false, false, true, true, true]);
        sweep(&folders, 0);
        assert_eq!(there(&files), [false, false, false, true, true]);
    }

    #[test]
    fn what_this_worker_did_not_write_stays() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("chat-attachments");
        let mine = copy(dir.path(), "outside.pdf", 9, 30 * DAY);
        let mut files: Vec<PathBuf> = [
            "notes.md",
            "1798409645034-notes.md",
            "1798409645034-B70B-notes.md",
            "2026-b70b-notes.md",
            "x1798409645034-b70b-notes.md",
            ".1798409645034-b70b.part",
            ".hidden.part",
        ]
        .map(|name| file(&folder, name, 9, 30 * DAY))
        .into();
        // A link and a folder with a name of ours.
        let name = folder.join("1798409645034-b70b-link.pdf");
        files.push(link(&mine, name, 30 * DAY));
        files.push(folder.join("1798409645034-b70b-folder"));
        std::fs::create_dir(&files[8]).unwrap();
        files.push(mine);
        sweep(&[folder], 0);
        assert_eq!(there(&files), [true; 10]);
    }

    #[test]
    fn a_folder_reached_through_a_link_is_not_ours() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real/scratchpad");
        std::fs::create_dir_all(&real).unwrap();
        symlink(dir.path().join("real"), dir.path().join("link")).unwrap();
        assert!(is_ours(dir.path(), &real));
        assert!(!is_ours(dir.path(), &dir.path().join("link/scratchpad")));
        assert!(!is_ours(dir.path(), &dir.path().join("link")));
        assert!(!is_ours(dir.path(), &dir.path().join("missing")));
    }

    #[tokio::test]
    async fn a_message_with_a_file_has_the_old_copies_removed() {
        let dir = tempfile::tempdir().unwrap();
        let w = tests_support::worker(dir.path());
        tests_support::record_calls(&w);
        tests_support::reply(
            &w,
            "session::get-attachment",
            |_| serde_json::json!({ "attachment": { "size": 5 }, "data": "bm90ZXM=", "offset": 0 }),
        );
        // The sub-agent's folder is its conversation's.
        for (id, claude) in [("s1", "c1"), ("sub-agent", "c1"), ("s2", "c2")] {
            let mut s = Sess::new(id, "/work");
            s.claude_session_id = Some(claude.into());
            w.world().sessions.insert(id.into(), s);
        }
        let scratchpad = |claude: &str| {
            let session = w.config.claude_tmp().join("-work").join(claude);
            session.join("scratchpad/chat-attachments")
        };
        let state = w.config.attach_dir();
        let elsewhere = dir.path().join("elsewhere");
        std::fs::create_dir_all(&state).unwrap();
        std::fs::create_dir(&elsewhere).unwrap();
        symlink(&elsewhere, state.join("s4")).unwrap();
        // The budget is met once the oldest of these is gone.
        let files = [
            copy(&scratchpad("c1"), "clip.mp4", 600 * MIB, 2 * DAY),
            copy(&scratchpad("c2"), "clip.mp4", 600 * MIB, 3 * DAY),
            copy(&state.join("s3"), "old.pdf", 1, 8 * DAY),
            // Conversations this worker does not follow.
            copy(&scratchpad("c9"), "old.pdf", 1, 8 * DAY),
            copy(&elsewhere, "old.pdf", 1, 8 * DAY),
        ];
        let message = serde_json::json!({ "content": [
            { "type": "file", "attachment_id": "a1", "name": "notes.txt" }] });
        let prompt = w.prompt_for("s1", &message).await;
        let sent = PathBuf::from(prompt.rsplit("\n- ").next().unwrap());
        assert_eq!(sent.parent(), files[0].parent());
        for _ in 0..500 {
            if there(&files[1..3]) == [false, false] {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(there(&files), [true, false, false, true, true]);
        assert_eq!(std::fs::read(&sent).unwrap(), b"notes");
    }
}
