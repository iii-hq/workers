//! When the saved copies of attachments go. The scratchpads are under `/tmp`,
//! which some computers keep in memory, and a copy may have 200 MiB. The
//! originals stay in session-manager. The ages and the size are acp-client's
//! (`acp-client/src/uploads.rs`).
//!
//! An agent works where the copies are: it edits one, and its tools write
//! beside them, some under a copy's name and with its times (`gunzip`,
//! `cp -p`). Neither a name nor a time tells such a file from a copy, so each
//! copy is recorded in its conversation as it was saved, and only one that is
//! still so goes. What was saved before there was a record stays.
//!
//! A conversation at work, or that waits for the person, keeps its copies
//! however old they are, and so does one this worker does not know (deleted,
//! say).

use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::ErrorKind;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::cli::sess::Sess;
use crate::cli::util::now_ms;
use crate::cli::worker::Worker;

const HOUR_MS: u64 = 60 * 60 * 1000;

/// How long a copy is kept.
const KEEP_FOR_MS: u64 = 7 * 24 * HOUR_MS;

/// What the copies may add up to; past it the oldest go.
const BUDGET: u64 = 1024 * 1024 * 1024;

/// Copies saved this recently stay, past the budget too.
const RECENT_MS: u64 = 24 * HOUR_MS;

/// How long a file that a cut-short download left is kept.
const PART_KEPT_FOR: Duration = Duration::from_millis(HOUR_MS);

/// A copy of an attachment, as it was saved.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedCopy {
    path: PathBuf,
    size: u64,
    /// The file's `ctime`, which every write and rename moves and no tool
    /// can set: an edited copy, or another file under its name, has its own.
    changed: (i64, i64),
    /// When it was saved (ms since 1970).
    at: u64,
}

impl SavedCopy {
    pub(super) fn of(path: &Path) -> std::io::Result<SavedCopy> {
        let meta = path.symlink_metadata()?;
        Ok(SavedCopy {
            path: path.to_path_buf(),
            size: meta.len(),
            changed: (meta.ctime(), meta.ctime_nsec()),
            at: now_ms(),
        })
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Only the saved file, also when it was replaced between checks.
    pub(crate) fn read_copy(&self, limit: usize) -> Option<Vec<u8>> {
        use std::io::Read;
        use std::os::unix::fs::OpenOptionsExt;

        if self.size > limit as u64 {
            return None;
        }
        let file = std::fs::File::options()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(&self.path)
            .ok()?;
        let same = || file.metadata().is_ok_and(|m| self.matches(&m));
        if !same() {
            return None;
        }
        let mut bytes = Vec::with_capacity(self.size as usize);
        (&file).take(self.size).read_to_end(&mut bytes).ok()?;
        (bytes.len() as u64 == self.size && same()).then_some(bytes)
    }

    fn matches(&self, meta: &std::fs::Metadata) -> bool {
        meta.is_file()
            && meta.len() == self.size
            && (meta.ctime(), meta.ctime_nsec()) == self.changed
    }

    /// Whether the file is still the one that was saved.
    async fn untouched(&self) -> std::io::Result<bool> {
        match tokio::fs::symlink_metadata(&self.path).await {
            Ok(meta) => Ok(self.matches(&meta)),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error),
        }
    }
}

/// Whether a turn runs in the conversation, or a card or a message waits.
fn at_work(s: &Sess) -> bool {
    s.turn.is_some()
        || !s.asks.is_empty()
        || !s.steers.is_empty()
        || !s.behind.is_empty()
        || crate::cli::message::waits(s)
}

impl Worker {
    /// Records the file just saved for the conversation `id`.
    pub(super) fn record_copy(self: &Arc<Self>, id: &str, path: &Path) {
        match SavedCopy::of(path) {
            Ok(copy) => {
                self.with(id, |s| s.copies.push(copy));
                self.save_state();
            }
            Err(error) => tracing::warn!(%error, "a saved attachment could not be recorded"),
        }
    }

    /// Removes the copies past their time, in the background: no turn waits
    /// for it. `just_saved` stay, whatever the clock says.
    pub(super) fn sweep_copies(self: &Arc<Self>, just_saved: Vec<PathBuf>) {
        let me = self.clone();
        tokio::spawn(async move { me.sweep(&just_saved, BUDGET).await });
    }

    async fn sweep(self: &Arc<Self>, just_saved: &[PathBuf], budget: u64) {
        // The turns a restart left running are not known before.
        if !self.is_resumed() {
            return;
        }
        self.remove_parts().await;
        let recorded: Vec<(String, SavedCopy)> = {
            let world = self.world();
            let sessions = world.sessions.values();
            sessions
                .flat_map(|s| s.copies.iter().map(|c| (s.session_id.clone(), c.clone())))
                .collect()
        };
        let mut copies = Vec::new();
        let mut gone = HashSet::new();
        for (id, copy) in recorded {
            match copy.untouched().await {
                Ok(true) => copies.push((id, copy)),
                Ok(false) => {
                    gone.insert(copy.path);
                }
                Err(error) => tracing::warn!(%error, "a saved attachment could not be read"),
            }
        }
        copies.sort_by_key(|(_, copy)| copy.at);
        let mut total: u64 = copies.iter().map(|(_, copy)| copy.size).sum();
        let now = now_ms();
        let mut needed: HashMap<String, bool> = HashMap::new();
        for (id, copy) in copies {
            let age = now.saturating_sub(copy.at);
            if age <= KEEP_FOR_MS && (age <= RECENT_MS || total <= budget) {
                // The ones after it are newer.
                break;
            }
            if just_saved.contains(&copy.path) || !self.is_ours(&copy.path) {
                continue;
            }
            if !needed.contains_key(&id) {
                needed.insert(id.clone(), self.needs_copies(&id).await);
            }
            // A turn may have started since, or the file have changed.
            if needed[&id]
                || self.with(&id, |s| at_work(s)) != Some(false)
                || !matches!(copy.untouched().await, Ok(true))
            {
                continue;
            }
            match tokio::fs::remove_file(&copy.path).await {
                Err(error) if error.kind() != ErrorKind::NotFound => {
                    tracing::warn!(%error, "an old copy of an attachment could not be removed");
                }
                _ => {
                    total -= copy.size;
                    gone.insert(copy.path);
                }
            }
        }
        if !gone.is_empty() {
            for s in self.world().sessions.values_mut() {
                s.copies.retain(|copy| !gone.contains(&copy.path));
            }
            self.save_state();
        }
    }

    /// Whether a sub-agent of the conversation `id` has not ended, or Claude
    /// Code works or waits on the person in it, by its own word: after a
    /// restart, this worker does not know of a card that is still open. When
    /// it does not say, it does.
    async fn needs_copies(&self, id: &str) -> bool {
        let children = self.with(id, |s| s.children.clone()).unwrap_or_default();
        let runs = |(_, child): &(_, String)| self.with(child, |c| !c.done) == Some(true);
        if children.iter().any(runs) {
            return true;
        }
        match self.with(id, |s| s.bg.clone()).flatten() {
            Some(bg) => self.claude_busy(&self.claude_config(id), &bg).await,
            None => false,
        }
    }

    /// Whether every folder of `path` below `/tmp`, or below the state
    /// folder, is a real one of this user, none a symbolic link.
    pub(crate) fn is_ours(&self, path: &Path) -> bool {
        let claude_tmp = self.config.claude_tmp();
        let roots = [claude_tmp.parent(), Some(&self.config.state_dir)];
        let root = roots.into_iter().flatten().find(|r| path.starts_with(r));
        // SAFETY: getuid has no preconditions and cannot fail.
        let uid = unsafe { libc::getuid() };
        root.is_some_and(|root| {
            path.ancestors()
                .skip(1)
                .take_while(|level| *level != root)
                .all(|level| {
                    let meta = level.symlink_metadata();
                    meta.is_ok_and(|meta| meta.is_dir() && meta.uid() == uid)
                })
        })
    }

    /// Removes what the downloads of a worker before this one left, cut
    /// short: this one's are removed as they end.
    async fn remove_parts(self: &Arc<Self>) {
        let ids: Vec<String> = self.world().sessions.keys().cloned().collect();
        // A sub-agent has its conversation's folder.
        let mut folders: BTreeSet<PathBuf> = ids
            .iter()
            .filter_map(|id| self.chat_attachments_dir(id))
            .collect();
        let me = self.clone();
        let removed = tokio::task::spawn_blocking(move || {
            let states = std::fs::read_dir(me.config.attach_dir());
            folders.extend(states.into_iter().flatten().flatten().map(|e| e.path()));
            let files = folders.iter().filter_map(|f| std::fs::read_dir(f).ok());
            for part in files.flatten().flatten().map(|file| file.path()) {
                if me.is_left_over(&part)
                    && let Err(error) = std::fs::remove_file(&part)
                {
                    tracing::warn!(%error, "a cut-short download could not be removed");
                }
            }
        });
        let _ = removed.await;
    }

    fn is_left_over(&self, path: &Path) -> bool {
        static PART: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"^\.([0-9]{13})-[0-9a-f]{16}\.part$").unwrap());
        let name = path.file_name().and_then(|name| name.to_str());
        let Some(began) = name.and_then(|name| PART.captures(name)) else {
            return false;
        };
        let old = path.symlink_metadata().is_ok_and(|meta| {
            let age = meta.modified().ok().and_then(|at| at.elapsed().ok());
            meta.is_file() && age.is_some_and(|age| age > PART_KEPT_FOR)
        });
        // This worker's start (`bg_base`), not the clock, tells one of its own.
        old && began[1].parse().is_ok_and(|at: u64| at < self.bg_base) && self.is_ours(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::owner::tests::fake_worker_with;
    use crate::cli::sess::{Pending, Steer, Turn};
    use crate::cli::worker::tests_support;
    use serde_json::json;
    use std::os::unix::fs::symlink;
    use std::time::SystemTime;

    const MIB: u64 = 1024 * 1024;
    const DAY_MS: u64 = 24 * HOUR_MS;

    /// A worker with the conversations `ids`, which are in one folder.
    fn worker(dir: &Path, ids: &[&str]) -> Arc<Worker> {
        let w = tests_support::worker(dir);
        tests_support::record_calls(&w);
        w.mark_resumed();
        for id in ids {
            let mut s = Sess::new(id, "/work");
            s.claude_session_id = Some(format!("claude-{id}"));
            w.world().sessions.insert(id.to_string(), s);
        }
        w
    }

    /// A file of `size` bytes, which take no room.
    fn file(path: PathBuf, size: u64) -> PathBuf {
        let file = std::fs::File::create(&path).unwrap();
        file.set_len(size).unwrap();
        path
    }

    fn set_modified(path: &Path, at: SystemTime) {
        let file = std::fs::File::options().write(true).open(path).unwrap();
        file.set_modified(at).unwrap();
    }

    /// A copy saved for `id` that long ago.
    fn copy(w: &Arc<Worker>, id: &str, name: &str, size: u64, age_ms: u64) -> PathBuf {
        let name = format!("1798409645034-b70b-{name}");
        let path = file(w.attachments_dir(id).unwrap().join(name), size);
        w.record_copy(id, &path);
        w.with(id, |s| s.copies.last_mut().unwrap().at -= age_ms);
        path
    }

    fn there(files: &[PathBuf]) -> Vec<bool> {
        files.iter().map(|f| f.symlink_metadata().is_ok()).collect()
    }

    fn recorded(w: &Worker) -> usize {
        let world = w.world();
        world.sessions.values().map(|s| s.copies.len()).sum()
    }

    #[tokio::test]
    async fn past_a_week_or_the_budget_the_oldest_go_but_none_of_the_last_day() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path(), &["s1", "s2"]);
        let files = [
            copy(&w, "s1", "8", 40, 7 * DAY_MS + HOUR_MS),
            copy(&w, "s1", "3", 40, 3 * DAY_MS),
            copy(&w, "s2", "4", 40, 4 * DAY_MS),
            copy(&w, "s2", "2", 40, 2 * DAY_MS),
            copy(&w, "s1", "today", 40, DAY_MS - HOUR_MS),
        ];
        w.sweep(&[], 160).await;
        assert_eq!(there(&files), [false, true, true, true, true]);
        w.sweep(&[], 80).await;
        assert_eq!(there(&files), [false, false, false, true, true]);
        w.sweep(&[], 0).await;
        assert_eq!(there(&files), [false, false, false, false, true]);
        assert_eq!(recorded(&w), 1);
    }

    #[tokio::test]
    async fn only_an_untouched_copy_goes() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path(), &["s1"]);
        let old = |name: &str| copy(&w, "s1", name, 9, 30 * DAY_MS);
        let (untouched, edited, replaced) = (old("a.csv.gz"), old("b.xlsx"), old("c.xlsx"));
        let time = |of: &Path| of.metadata().unwrap().modified().unwrap();
        let times = [&untouched, &edited, &replaced].map(|copy| time(copy));
        // `gunzip -k`: under the copy's name, with its time.
        let unpacked = file(untouched.with_extension(""), 9);
        // As many bytes as before, and the time put back.
        std::fs::write(&edited, "nine more").unwrap();
        // As an editor saves: another file under the name.
        let draft = file(dir.path().join("draft"), 9);
        std::fs::rename(&draft, &replaced).unwrap();
        // By a version that recorded nothing.
        let folder = untouched.parent().unwrap();
        let before = file(folder.join("1788409645034-b70b-d.pdf"), 9);
        for (path, time) in [&unpacked, &edited, &replaced].into_iter().zip(times) {
            set_modified(path, time);
        }
        w.sweep(&[], 0).await;
        let files = [untouched, unpacked, edited, replaced, before];
        assert_eq!(there(&files), [false, true, true, true, true]);
        // They are no copies any more.
        assert_eq!(recorded(&w), 0);
    }

    #[tokio::test]
    async fn a_conversation_at_work_or_that_waits_keeps_its_copies() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path(), &["s1", "s2"]);
        let files = [
            copy(&w, "s1", "old", 9, 30 * DAY_MS),
            copy(&w, "s2", "newer", 9, 29 * DAY_MS),
        ];
        let begin: [fn(&mut Sess); 5] = [
            |s| s.turn = Some(Turn::new("t1", now_ms())),
            |s| {
                let card = Pending {
                    request: json!({}),
                    tx: None,
                };
                s.asks.push(("q1".into(), card));
            },
            |s| {
                s.steers.push(Steer {
                    entry_id: "e1".into(),
                    turn_id: "t1".into(),
                    text: None,
                    typed: None,
                    held: false,
                })
            },
            |s| {
                let waits = json!({ "message": { "role": "user", "content": "go on" } });
                s.behind.push(serde_json::from_value(waits).unwrap());
            },
            |s| s.held = Some(serde_json::from_value(held_message()).unwrap()),
        ];
        for (n, begin) in begin.into_iter().enumerate() {
            w.with("s1", begin);
            w.sweep(&[], 0).await;
            assert_eq!(there(&files[..1]), [true], "{n}");
            w.with("s1", |s| {
                s.turn = None;
                s.asks.clear();
                s.steers.clear();
                s.behind.clear();
                s.held = None;
            });
        }
        // The other conversation's went meanwhile.
        assert_eq!(there(&files), [true, false]);
        // A sub-agent of its that has not written for long.
        w.with("s1", |s| s.children.push(("a1".into(), "s2".into())));
        w.sweep(&[], 0).await;
        assert_eq!(there(&files[..1]), [true]);
        w.with("s2", |s| s.done = true);
        w.sweep(&[], 0).await;
        assert_eq!(there(&files), [false, false]);
    }

    fn held_message() -> serde_json::Value {
        json!({
            "question": "cc_msg_1", "asked_ms": 1,
            "dialog": { "lines": [], "deliver": "Deliver", "decline": "Decline" },
            "sender": { "name": "acme-api", "where": "unknown" },
        })
    }

    // Prevents: the copies of a conversation that waits on a card removed
    // after a restart, when only Claude Code knows of the card.
    #[tokio::test]
    async fn what_claude_code_says_of_its_session_counts() {
        let dir = tempfile::tempdir().unwrap();
        let rows = dir.path().join("rows");
        let script = format!("#!/bin/sh\ncat '{}'\n", rows.display());
        let w = fake_worker_with(dir.path(), &script);
        w.mark_resumed();
        let files = [copy(&w, "c1", "old", 9, 30 * DAY_MS)];
        let row = |more: &str| {
            format!(r#"[{{"id":"ab12cd34","pid":7,"kind":"background","sessionId":"u1",{more}}}]"#)
        };
        for busy in [
            row(r#""status":"busy""#),
            row(r#""status":"idle","waitingFor":"permission prompt""#),
            "it does not answer".into(),
        ] {
            std::fs::write(&rows, &busy).unwrap();
            w.sweep(&[], 0).await;
            assert_eq!(there(&files), [true], "{busy}");
        }
        std::fs::write(&rows, row(r#""status":"idle""#)).unwrap();
        w.sweep(&[], 0).await;
        assert_eq!(there(&files), [false]);
    }

    // Prevents: a copy a background command edits while the sweep asks Claude
    // Code about its conversation removed with the edit.
    #[tokio::test]
    async fn a_copy_changed_while_the_sweep_runs_stays() {
        let dir = tempfile::tempdir().unwrap();
        let sheet = dir.path().join("sheet");
        let script = format!("#!/bin/sh\necho 1 >> '{}'\necho '[]'\n", sheet.display());
        let w = fake_worker_with(dir.path(), &script);
        w.mark_resumed();
        let files = [copy(&w, "c1", "a.csv", 9, 30 * DAY_MS)];
        symlink(&files[0], &sheet).unwrap();
        w.sweep(&[], 0).await;
        assert_eq!(there(&files), [true]);
    }

    #[tokio::test]
    async fn a_conversation_that_is_not_known_keeps_its_copies() {
        let dir = tempfile::tempdir().unwrap();
        let w = tests_support::worker(dir.path());
        w.world()
            .sessions
            .insert("s1".into(), Sess::new("s1", "/work"));
        let files = [copy(&w, "s1", "old", 9, 30 * DAY_MS)];
        // Its turns are not picked up yet.
        w.sweep(&[], 0).await;
        assert_eq!(there(&files), [true]);
        // Deleted.
        w.mark_resumed();
        let s = w.world().sessions.remove("s1").unwrap();
        w.sweep(&[], 0).await;
        assert_eq!(there(&files), [true]);
        w.world().sessions.insert("s1".into(), s);
        w.sweep(&[], 0).await;
        assert_eq!(there(&files), [false]);
    }

    // Prevents: the files of the message at hand removed before Claude Code
    // reads them, when the clock is set forward as they are saved.
    #[tokio::test]
    async fn the_files_just_saved_stay_whatever_the_clock_says() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path(), &["s1"]);
        let files = [
            copy(&w, "s1", "a", 9, 30 * DAY_MS),
            copy(&w, "s1", "b", 9, 30 * DAY_MS),
        ];
        w.sweep(&files[1..], 0).await;
        assert_eq!(there(&files), [false, true]);
    }

    #[tokio::test]
    async fn nothing_goes_through_a_link() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path(), &["s1"]);
        let files = [copy(&w, "s1", "old", 9, 30 * DAY_MS)];
        let folder = files[0].parent().unwrap().parent().unwrap();
        let elsewhere = dir.path().join("elsewhere");
        std::fs::rename(folder, &elsewhere).unwrap();
        symlink(&elsewhere, folder).unwrap();
        w.sweep(&[], 0).await;
        assert_eq!(there(&files), [true]);
    }

    #[tokio::test]
    async fn only_what_an_earlier_workers_download_left_goes() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path(), &["s1"]);
        let scratchpad = w.chat_attachments_dir("s1").unwrap();
        let state = w.config.attach_dir().join("s9");
        let part = |folder: &Path, name: String, age: Duration| {
            std::fs::create_dir_all(folder).unwrap();
            let path = file(folder.join(name), 9);
            set_modified(&path, SystemTime::now() - age);
            path
        };
        let named = |at: u64| format!(".{at}-0123456789abcdef.part");
        let (before, old) = (w.bg_base - 1, 2 * PART_KEPT_FOR);
        let files = [
            part(&scratchpad, named(before), old),
            part(&state, named(before), old),
            part(&scratchpad, named(before - 1), PART_KEPT_FOR / 2),
            // This worker's, which the clock says is old.
            part(&scratchpad, named(w.bg_base), old),
            part(&scratchpad, format!(".{before}-b70b.part"), old),
            part(&scratchpad, "movie.part".into(), old),
        ];
        w.sweep(&[], 0).await;
        assert_eq!(there(&files), [false, false, true, true, true, true]);
    }

    #[tokio::test]
    async fn a_message_with_a_file_has_the_old_copies_removed_after_a_restart_too() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path(), &["s1", "s2"]);
        // The budget is met once the oldest of them is gone.
        let files = [
            copy(&w, "s1", "clip.mp4", 600 * MIB, 2 * DAY_MS),
            copy(&w, "s2", "clip.mp4", 600 * MIB, 3 * DAY_MS),
        ];
        w.flush_state().await;
        let w = worker(dir.path(), &[]);
        w.load_state().await;
        tests_support::reply(
            &w,
            "session::get-attachment",
            |_| json!({ "attachment": { "size": 5 }, "data": "bm90ZXM=", "offset": 0 }),
        );
        let message = json!({ "content": [
            { "type": "file", "attachment_id": "a1", "name": "notes.txt" }] });
        let prompt = w.prompt_for("s1", &message).await;
        let sent = PathBuf::from(prompt.rsplit("\n- ").next().unwrap());
        for _ in 0..500 {
            if there(&files) == [true, false] && recorded(&w) == 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(there(&files), [true, false]);
        assert_eq!(std::fs::read(&sent).unwrap(), b"notes");
        assert_eq!(recorded(&w), 2);
    }
}
