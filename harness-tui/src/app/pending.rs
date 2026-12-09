//! What a message kept as a draft at quit needs beside its text.
//!
//! A message that did not go out by quit goes back into its conversation's
//! draft, and the engine's draft holds only text. Two things would be lost
//! with it: its `msg-` id when `harness::send` was issued and no answer came
//! (the engine may have it, and only the same id lets it tell a resend is
//! the same message), and the permission mode chosen for the conversation's
//! first send while it was not confirmed (without it the recovered message
//! would go out under whatever mode the engine has). Both are kept here, in
//! a local file readable by its owner only, keyed by session, until the
//! send is confirmed or no longer applies.
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// One conversation's kept send.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Entry {
    /// The message, as it went back into the draft.
    pub text: String,
    /// Its `msg-` id, when the engine may have received it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
    /// The mode chosen for the conversation's first send, not confirmed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    pub saved_at_ms: u64,
}

impl Entry {
    /// Without a key or a mode the draft's text says it all.
    fn holds_anything(&self) -> bool {
        self.message_id.is_some() || self.mode.is_some()
    }

    /// Whether `draft` still holds the message this entry was kept for.
    pub(crate) fn matches(&self, draft: &str) -> bool {
        !self.text.trim().is_empty() && draft.contains(&self.text)
    }
}

type Entries = BTreeMap<String, Entry>;

/// The kept sends, by session, and the file they live in; with no file
/// (tests) they last as long as the process.
#[derive(Debug, Default)]
pub(crate) struct Pending {
    path: Option<PathBuf>,
    entries: Entries,
    /// Why the file could not be read, until it was told once.
    warning: Option<String>,
}

impl Pending {
    /// The sends kept in `path`. A missing file keeps none; one that cannot
    /// be read or parsed is ignored, with a warning to tell once, and is
    /// replaced on the next change.
    pub(crate) fn open(path: Option<PathBuf>) -> Self {
        let (entries, warning) = match path.as_deref().map(read) {
            None | Some(Ok(None)) => (Entries::new(), None),
            Some(Ok(Some(entries))) => (entries, None),
            Some(Err(e)) => (
                Entries::new(),
                Some(format!("Ignored the unsent-message file: {e}")),
            ),
        };
        Self {
            path,
            entries,
            warning,
        }
    }

    pub(crate) fn take_warning(&mut self) -> Option<String> {
        self.warning.take()
    }

    pub(crate) fn get(&self, session_id: &str) -> Option<&Entry> {
        self.entries.get(session_id)
    }

    /// Keep `text`, left at quit, with what it needs beside it. Nothing to
    /// keep beside it leaves an older entry of the session as it was.
    pub(crate) fn keep(
        &mut self,
        session_id: &str,
        text: &str,
        message_id: Option<&str>,
        mode: Option<&str>,
    ) -> Result<(), String> {
        let entry = Entry {
            text: text.to_string(),
            message_id: message_id.map(str::to_string),
            mode: mode.map(str::to_string),
            saved_at_ms: now_ms(),
        };
        if !entry.holds_anything() {
            return Ok(());
        }
        self.update(session_id, |kept| *kept = Some(entry))
    }

    /// The kept text no longer goes out as it was: its key goes.
    pub(crate) fn drop_key(&mut self, session_id: &str) -> Result<(), String> {
        self.update(session_id, |kept| {
            if let Some(entry) = kept {
                entry.message_id = None;
            }
        })
    }

    /// `:perm off`, or the first send went out: the kept mode goes.
    pub(crate) fn drop_mode(&mut self, session_id: &str) -> Result<(), String> {
        self.update(session_id, |kept| {
            if let Some(entry) = kept {
                entry.mode = None;
            }
        })
    }

    /// The session is gone, or its draft no longer holds the kept text.
    pub(crate) fn remove(&mut self, session_id: &str) -> Result<(), String> {
        self.update(session_id, |kept| *kept = None)
    }

    /// A send to the session was confirmed. When it was the kept one (same
    /// key, or same text) the entry goes; another one was the first send,
    /// so only the mode goes.
    pub(crate) fn confirmed(
        &mut self,
        session_id: &str,
        message_id: &str,
        text: &str,
    ) -> Result<(), String> {
        self.update(session_id, |kept| match kept {
            Some(entry)
                if entry.message_id.as_deref() == Some(message_id) || entry.text == text =>
            {
                *kept = None;
            }
            Some(entry) => entry.mode = None,
            None => {}
        })
    }

    /// Change the session's entry and write the file when it changed. The
    /// file is read again first, so another harness-tui's entries stay;
    /// when it cannot be written the change still holds for this run.
    fn update(
        &mut self,
        session_id: &str,
        change: impl FnOnce(&mut Option<Entry>),
    ) -> Result<(), String> {
        let before = self.entries.get(session_id).cloned();
        let mut after = before.clone();
        change(&mut after);
        let after = after.filter(Entry::holds_anything);
        if after == before {
            return Ok(());
        }
        let Some(path) = self.path.clone() else {
            set(&mut self.entries, session_id, after);
            return Ok(());
        };
        if let Ok(Some(entries)) = read(&path) {
            self.entries = entries;
        }
        set(&mut self.entries, session_id, after);
        write(&path, &self.entries).map_err(|e| format!("Could not save {}: {e}", path.display()))
    }
}

fn set(entries: &mut Entries, session_id: &str, entry: Option<Entry>) {
    match entry {
        Some(entry) => {
            entries.insert(session_id.to_string(), entry);
        }
        None => {
            entries.remove(session_id);
        }
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// `$XDG_STATE_HOME/harness-tui/pending.json`, else the same under
/// `~/.local/state`.
pub(crate) fn default_path() -> Option<PathBuf> {
    file_in(std::env::var_os("XDG_STATE_HOME"), std::env::var_os("HOME"))
}

/// Where the file lives for these `XDG_STATE_HOME` and `HOME` values. A
/// relative `XDG_STATE_HOME` is invalid and ignored, as the spec says.
fn file_in(state: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    let absolute = |dir: Option<OsString>| dir.map(PathBuf::from).filter(|p| p.is_absolute());
    let base = absolute(state).or_else(|| Some(absolute(home)?.join(".local").join("state")))?;
    Some(base.join("harness-tui").join("pending.json"))
}

/// The entries in `path`; `None` when there is no file yet.
fn read(path: &Path) -> Result<Option<Entries>, String> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|e| e.to_string()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

/// Write `entries` to `path` whole or not at all: a temporary file only its
/// owner can read, renamed over the old one.
fn write(path: &Path, entries: &Entries) -> io::Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::other("the file has no folder"))?;
    let mut folder = fs::DirBuilder::new();
    folder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut folder, 0o700);
    folder.create(dir)?;
    let temp = dir.join(format!(".pending.{}.tmp", std::process::id()));
    // A crashed run with the same process id may have left it.
    if temp.exists() {
        fs::remove_file(&temp)?;
    }
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let written = options.open(&temp).and_then(|mut file| {
        file.write_all(&serde_json::to_vec_pretty(entries)?)?;
        file.sync_all()
    });
    let renamed = written.and_then(|()| fs::rename(&temp, path));
    if renamed.is_err() {
        // Best effort: the error that matters is the write's.
        let _ = fs::remove_file(&temp);
    }
    renamed
}

#[cfg(test)]
mod tests {
    use super::super::Field;
    use super::super::modes::{Gate, ModeGate, ModeWrites, mode_gate};
    use super::*;

    /// A folder of its own under the system's temporary folder, removed on
    /// drop.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("harness-tui-pending-{}-{name}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            Self(dir)
        }

        /// Where the file goes, in a folder not created yet.
        fn file(&self) -> PathBuf {
            self.0.join("state").join("pending.json")
        }

        fn open(&self) -> Pending {
            Pending::open(Some(self.file()))
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn kept_sends_survive_a_restart_in_a_file_only_their_owner_reads() {
        let scratch = Scratch::new("round-trip");
        let mut pending = scratch.open();
        pending
            .keep("s", "hello", Some("msg-1"), Some("manual"))
            .unwrap();
        let kept = scratch.open().get("s").cloned().unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(scratch.file()).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        assert_eq!(
            (
                kept.text.as_str(),
                kept.message_id.as_deref(),
                kept.mode.as_deref()
            ),
            ("hello", Some("msg-1"), Some("manual"))
        );
    }

    #[test]
    fn an_unchanged_resend_reuses_the_kept_key_and_an_edit_drops_it() {
        let scratch = Scratch::new("key");
        let mut pending = scratch.open();
        pending
            .keep("s", "hello", Some("msg-1"), Some("manual"))
            .unwrap();
        let kept = scratch.open().get("s").cloned().unwrap();
        let mut field = Field::default();
        let restored = kept.matches("typing\n\nhello");
        field.keep_key("s", &kept.text, "msg-1");
        let unchanged = field.take_key("s", "hello");
        field.keep_key("s", &kept.text, "msg-1");
        let edited = field.take_key("s", "hello!");
        pending.drop_key("s").unwrap();
        let after = scratch.open().get("s").cloned().unwrap();
        assert_eq!(
            (
                restored,
                unchanged.as_deref(),
                edited,
                after.message_id,
                after.mode
            ),
            (true, Some("msg-1"), None, None, Some("manual".to_string()))
        );
    }

    #[test]
    fn a_kept_mode_holds_the_first_send_until_it_is_confirmed() {
        let mut writes = ModeWrites::default();
        // As reopening the conversation restores it.
        writes.pick("s", "manual");
        let unknown_gate = mode_gate(writes.needs_mode("s"), Gate::Pending);
        let gate = mode_gate(writes.needs_mode("s"), Gate::Present);
        writes.need("s", true);
        let written = writes.begin("s").map(|(mode, _)| mode);
        let waiting = writes.ready("s");
        writes.settle("s", true);
        assert_eq!(
            (unknown_gate, gate, written, waiting, writes.ready("s")),
            (
                ModeGate::Hold,
                ModeGate::Write,
                Some("manual".to_string()),
                None,
                Some(true)
            )
        );
    }

    #[test]
    fn perm_off_drops_the_kept_mode_and_an_entry_left_with_nothing() {
        let scratch = Scratch::new("perm-off");
        let mut pending = scratch.open();
        pending
            .keep("s", "hi", Some("msg-1"), Some("manual"))
            .unwrap();
        pending.keep("t", "yo", None, Some("auto")).unwrap();
        pending.drop_mode("s").unwrap();
        pending.drop_mode("t").unwrap();
        let reopened = scratch.open();
        let s = reopened
            .get("s")
            .map(|e| (e.message_id.clone(), e.mode.clone()));
        assert_eq!(
            (s, reopened.get("t")),
            (Some((Some("msg-1".to_string()), None)), None)
        );
    }

    #[test]
    fn a_confirmed_send_takes_its_kept_entry_along() {
        let mut pending = Pending::default();
        pending
            .keep("s", "hi", Some("msg-1"), Some("manual"))
            .unwrap();
        pending.confirmed("s", "msg-2", "another").unwrap();
        let after_other = pending.get("s").map(|e| e.mode.clone());
        pending.confirmed("s", "msg-1", "hi").unwrap();
        assert_eq!((after_other, pending.get("s")), (Some(None), None));
    }

    #[test]
    fn a_corrupt_file_is_ignored_with_one_warning() {
        let scratch = Scratch::new("corrupt");
        let file = scratch.file();
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "{ not json").unwrap();
        let mut pending = scratch.open();
        let warnings = (pending.take_warning().is_some(), pending.take_warning());
        pending.keep("s", "hi", Some("msg-1"), None).unwrap();
        let replaced = scratch.open().get("s").is_some();
        assert_eq!((warnings, replaced), ((true, None), true));
    }

    #[test]
    fn the_file_lives_under_xdg_state_home_or_else_home() {
        let state = file_in(Some("/state".into()), Some("/home/u".into()));
        let relative = file_in(Some("state".into()), Some("/home/u".into()));
        let none = file_in(None, None);
        assert_eq!(
            (state, relative, none),
            (
                Some(PathBuf::from("/state/harness-tui/pending.json")),
                Some(PathBuf::from(
                    "/home/u/.local/state/harness-tui/pending.json"
                )),
                None
            )
        );
    }
}
