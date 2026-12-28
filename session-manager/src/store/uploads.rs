//! The uploads in parts [`FsStore`](super::FsStore) stages on disk.
//!
//! An upload is a pair of files in its session's attachment folder:
//! `<upload_id>.upload`, the [`StagedUpload`], and `<upload_id>.part`, the
//! bytes so far. The state is written before the part exists and removed
//! after it, so a part always has its state; how much is held is the part's
//! length. Neither has an attachment's extension, so nothing is an
//! attachment before the finish, which renames the part to
//! `<attachment_id>.bin` and then writes `<attachment_id>.json`.
//!
//! The names of a session's files are chosen here too, for an upload and for
//! an attachment stored whole: one lock is held from looking at the names
//! taken until the file that takes the new one is on disk. Every instance
//! that stores here, bridged ones included, goes through it.
//!
//! Everything an upload needs is on disk: a restart in the middle loses only
//! the running SHA-256, which is made again from the part. Every call here
//! blocks on files; the store runs them on the blocking pool, where a call
//! whose caller gave up still runs to its end.

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read as _, Seek, SeekFrom, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, TryLockError};

use iii_sdk::fx::{Delete, Fx, Read, Write};
use sha2::{Digest, Sha256};

use super::fs::{
    attachment_metas, encode_session_id, read_attachment_meta, session_folder, write_atomically,
    write_attachment_meta,
};
use super::{AppendedUpload, FinishedUpload, StagedUpload, StartedUpload, StoreError};
use crate::fx::Sessions;
use crate::names::unique_name;
use crate::types::AttachmentMeta;

/// The most uploads open at once in one session, and in all of them.
pub(crate) const MAX_OPEN_IN_SESSION: usize = 32;
pub(crate) const MAX_OPEN: usize = 128;

pub(super) struct Uploads {
    /// `<data_dir>/attachments`.
    root: PathBuf,
    /// Held from choosing a name to the write that takes it. Before `table`.
    naming: Mutex<()>,
    /// `None` until the first use walks the folders.
    table: Mutex<Option<Table>>,
}

#[derive(Default)]
struct Table {
    /// Upload id -> upload.
    uploads: HashMap<String, Arc<Entry>>,
    /// The state files that did not read: uploads nobody can go on with.
    unreadable: Vec<PathBuf>,
}

struct Entry {
    /// What a listing sees, without waiting for a write.
    seen: Mutex<StagedUpload>,
    /// Held by whatever uses the upload's files, one call at a time. `None`
    /// once the files are gone, for a call that was waiting its turn.
    hash: Mutex<Option<RunningHash>>,
}

/// The SHA-256 of a part's first `bytes` bytes.
#[derive(Default)]
struct RunningHash {
    sha256: Sha256,
    bytes: u64,
}

impl RunningHash {
    /// Hash what the file holds past `self.bytes`, up to `end`.
    fn catch_up(&mut self, path: &Path, end: u64) -> std::io::Result<()> {
        if self.bytes == end {
            return Ok(());
        }
        let mut file = File::open(path).fx::<Read<Sessions>>()?;
        file.seek(SeekFrom::Start(self.bytes))?;
        let mut rest = file.take(end - self.bytes);
        let mut buffer = vec![0; 256 * 1024];
        loop {
            let read = match rest.read(&mut buffer) {
                Ok(0) => return Ok(()),
                Ok(read) => read,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            };
            self.sha256.update(&buffer[..read]);
            self.bytes += read as u64;
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poison| poison.into_inner())
}

fn failed(doing: &str, path: &Path, e: std::io::Error) -> StoreError {
    StoreError(format!("{doing} {}: {e}", path.display()))
}

/// The file's length; `None` when there is no file.
fn length_of(path: &Path) -> Result<Option<u64>, StoreError> {
    match std::fs::metadata(path).fx::<Read<Sessions>>() {
        Ok(stat) => Ok(Some(stat.len())),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(failed("stat", path, e)),
    }
}

fn remove_file(path: &Path) -> Result<(), StoreError> {
    match std::fs::remove_file(path).fx::<Delete<Sessions>>() {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(failed("remove", path, e)),
        _ => Ok(()),
    }
}

/// When the file was last written, in milliseconds since epoch; `None` when
/// there is no file.
fn written_at(path: &Path) -> Result<Option<i64>, StoreError> {
    let stat = std::fs::metadata(path).fx::<Read<Sessions>>();
    let modified = match stat.and_then(|stat| stat.modified()) {
        Ok(modified) => modified,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(failed("stat", path, e)),
    };
    let since = modified
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    Ok(Some(i64::try_from(since.as_millis()).unwrap_or(i64::MAX)))
}

/// Remove an upload whose state does not read, unless something of it was
/// written since `before`; whether nothing of it is left.
fn remove_unreadable(state: &Path, before: i64) -> Result<bool, StoreError> {
    let part = state.with_extension("part");
    if written_at(state)?.max(written_at(&part)?) >= Some(before) {
        return Ok(false);
    }
    remove_file(&part)?;
    remove_file(state)?;
    Ok(true)
}

/// Whether the file has exactly `bytes` at `offset`.
fn holds(path: &Path, offset: u64, bytes: &[u8]) -> Result<bool, StoreError> {
    if bytes.is_empty() {
        return Ok(true);
    }
    let read = || {
        let mut file = File::open(path).fx::<Read<Sessions>>()?;
        file.seek(SeekFrom::Start(offset))?;
        let mut held = vec![0; bytes.len()];
        file.read_exact(&mut held)?;
        Ok(held == bytes)
    };
    read().map_err(|e| failed("read", path, e))
}

/// Write `bytes` at the end of the part, which is `offset`. A write that
/// fails halfway is undone, so the part's length stays what was accepted.
fn write_at_end(path: &Path, offset: u64, bytes: &[u8]) -> Result<(), StoreError> {
    let write = || {
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
            .fx::<Write<Sessions>>()?;
        file.seek(SeekFrom::Start(offset))?;
        file.write_all(bytes)
            .fx::<Write<Sessions>>()
            .inspect_err(|_| {
                let _ = file.set_len(offset).fx::<Write<Sessions>>();
            })
    };
    write().map_err(|e: std::io::Error| failed("write", path, e))
}

impl Uploads {
    /// `root` is the folder of every session's attachment folder.
    pub(super) fn new(root: PathBuf) -> Self {
        Self {
            root,
            naming: Mutex::new(()),
            table: Mutex::new(None),
        }
    }

    fn folder(&self, session_id: &str) -> PathBuf {
        self.root.join(session_folder(session_id))
    }

    /// The session's folder, made when it has none.
    fn make_folder(&self, session_id: &str) -> Result<(), StoreError> {
        let folder = self.folder(session_id);
        std::fs::create_dir_all(&folder)
            .fx::<Write<Sessions>>()
            .map_err(|e| failed("create", &folder, e))
    }

    /// A file of the session, laid out as the attachments are.
    fn path(&self, session_id: &str, id: &str, extension: &str) -> PathBuf {
        self.folder(session_id)
            .join(format!("{}.{extension}", encode_session_id(id)))
    }

    fn part_path(&self, upload: &StagedUpload) -> PathBuf {
        self.path(&upload.session_id, &upload.upload_id, "part")
    }

    fn state_path(&self, upload: &StagedUpload) -> PathBuf {
        self.path(&upload.session_id, &upload.upload_id, "upload")
    }

    /// Where its attachment is, the bytes (`bin`) or the metadata (`json`).
    fn attachment_path(&self, upload: &StagedUpload, extension: &str) -> PathBuf {
        self.path(&upload.session_id, &upload.attachment_id, extension)
    }

    fn save(&self, upload: &StagedUpload) -> Result<(), StoreError> {
        let json =
            serde_json::to_vec(upload).map_err(|e| StoreError(format!("serialize upload: {e}")))?;
        write_atomically(&self.state_path(upload), &json)
    }

    /// Where the bytes are and how many. A finish cut between its two steps
    /// left them under the attachment's name already.
    fn held(&self, upload: &StagedUpload) -> Result<(PathBuf, u64), StoreError> {
        let part = self.part_path(upload);
        if let Some(length) = length_of(&part)? {
            return Ok((part, length));
        }
        let moved = self.attachment_path(upload, "bin");
        match length_of(&moved)? {
            Some(length) => Ok((moved, length)),
            None => Ok((part, 0)),
        }
    }

    fn attachment(&self, upload: &StagedUpload) -> Result<Option<AttachmentMeta>, StoreError> {
        read_attachment_meta(&self.attachment_path(upload, "json"))
    }

    /// The upload of a state file, as far as its bytes and its attachment say
    /// it got.
    fn read(&self, state: &Path) -> Result<StagedUpload, StoreError> {
        let raw = std::fs::read(state)
            .fx::<Read<Sessions>>()
            .map_err(|e| failed("read", state, e))?;
        let mut upload: StagedUpload = serde_json::from_slice(&raw)
            .map_err(|e| StoreError(format!("malformed upload {}: {e}", state.display())))?;
        upload.finished = upload.finished || self.attachment(&upload)?.is_some();
        upload.received = if upload.finished {
            upload.size
        } else {
            self.held(&upload)?.1
        };
        Ok(upload)
    }

    /// Every upload on disk, as the last run left it.
    fn walk(&self) -> Result<Table, StoreError> {
        let mut found = Table::default();
        let sessions = match std::fs::read_dir(&self.root).fx::<Read<Sessions>>() {
            Ok(sessions) => sessions,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(found),
            Err(e) => return Err(failed("read", &self.root, e)),
        };
        for session in sessions.flatten() {
            let Ok(files) = std::fs::read_dir(session.path()).fx::<Read<Sessions>>() else {
                continue;
            };
            for file in files.flatten() {
                let path = file.path();
                if path.extension().and_then(|x| x.to_str()) != Some("upload") {
                    continue;
                }
                // One that cannot be read costs that upload, never the others.
                let upload = match self.read(&path) {
                    Ok(upload) => upload,
                    Err(e) => {
                        tracing::warn!(file = %path.display(), error = %e, "skipping an unreadable upload");
                        found.unreadable.push(path);
                        continue;
                    }
                };
                found.insert(upload);
            }
        }
        Ok(found)
    }

    fn with_table<T>(&self, f: impl FnOnce(&mut Table) -> T) -> Result<T, StoreError> {
        let mut table = lock(&self.table);
        if table.is_none() {
            *table = Some(self.walk()?);
        }
        Ok(f(table.as_mut().expect("walked above")))
    }

    fn find(&self, session_id: &str, upload_id: &str) -> Result<Option<Arc<Entry>>, StoreError> {
        let entry = self.with_table(|table| table.uploads.get(upload_id).cloned())?;
        Ok(entry.filter(|entry| lock(&entry.seen).session_id == session_id))
    }

    /// `name`, or its first numbered form that no attachment and no open
    /// upload of the session has. It is the caller's from the file written
    /// under `self.naming`, held since before this.
    fn free_name(&self, session_id: &str, name: &str) -> Result<String, StoreError> {
        // The uploads first: one finished in between is then in both lists.
        let mut taken: Vec<String> = self
            .staged(Some(session_id))?
            .into_iter()
            .filter(|upload| !upload.finished)
            .map(|upload| upload.name)
            .collect();
        for meta in attachment_metas(&self.folder(session_id))? {
            match meta {
                Ok(meta) => taken.push(meta.name),
                // Its name is not known; that must not stop the next files.
                Err(e) => {
                    tracing::warn!(session_id, error = %e, "a new file is named without knowing this one's name")
                }
            }
        }
        Ok(unique_name(name, taken.iter().map(String::as_str)))
    }

    /// Store an attachment under the first free form of its name; that name.
    pub(super) fn add_attachment(
        &self,
        mut meta: AttachmentMeta,
        bytes: Vec<u8>,
    ) -> Result<String, StoreError> {
        self.make_folder(&meta.session_id)?;
        let path = |extension| self.path(&meta.session_id, &meta.attachment_id, extension);
        let (bin, json) = (path("bin"), path("json"));
        // The bytes before the name: nobody waits for a large file's write.
        write_atomically(&bin, &bytes)?;
        drop(bytes);
        let _naming = lock(&self.naming);
        meta.name = self.free_name(&meta.session_id, &meta.name)?;
        write_attachment_meta(&json, &meta)?;
        Ok(meta.name)
    }

    /// The key, the limits and the name are looked at under one lock: of two
    /// starts at once, the second sees the first.
    // Not named `create`: the fx scan joins by name, and the `.create(true)` of
    // an append would reach it.
    pub(super) fn stage(&self, asked: &StagedUpload) -> Result<StartedUpload, StoreError> {
        let _naming = lock(&self.naming);
        let uploads = self.staged(None)?;
        let in_session = |upload: &&StagedUpload| upload.session_id == asked.session_id;
        let known = asked.client_key.as_ref().and_then(|key| {
            let mut of_session = uploads.iter().filter(in_session);
            of_session.find(|upload| upload.client_key.as_ref() == Some(key))
        });
        if let Some(known) = known {
            let upload = known.clone();
            if !known.same_file(asked) {
                return Ok(StartedUpload::OtherFile { upload });
            }
            // A finished one leads to its attachment, as long as there is
            // one: deleted since, the file is sent anew.
            if !known.finished || matches!(self.attachment(known), Ok(Some(_))) {
                return Ok(StartedUpload::Open { upload });
            }
            self.remove(known)?;
            self.with_table(|table| table.uploads.remove(&known.upload_id))?;
        }

        let open: Vec<&StagedUpload> = uploads.iter().filter(|upload| !upload.finished).collect();
        let here = open.iter().copied().filter(in_session).count();
        for (open, most, in_session) in [
            (here, MAX_OPEN_IN_SESSION, true),
            (open.len(), MAX_OPEN, false),
        ] {
            if open >= most {
                return Ok(StartedUpload::Full { open, in_session });
            }
        }

        self.make_folder(&asked.session_id)?;
        let mut upload = asked.clone();
        upload.name = self.free_name(&asked.session_id, &asked.name)?;
        self.save(&upload)?;
        self.with_table(|table| table.insert(upload.clone()))?;
        Ok(StartedUpload::Open { upload })
    }

    pub(super) fn staged(&self, session_id: Option<&str>) -> Result<Vec<StagedUpload>, StoreError> {
        self.with_table(|table| {
            table
                .uploads
                .values()
                .map(|entry| lock(&entry.seen).clone())
                .filter(|upload| session_id.is_none_or(|id| id == upload.session_id))
                .collect()
        })
    }

    pub(super) fn append(
        &self,
        session_id: &str,
        upload_id: &str,
        offset: u64,
        bytes: &[u8],
        now: i64,
    ) -> Result<Option<AppendedUpload>, StoreError> {
        let Some(entry) = self.find(session_id, upload_id)? else {
            return Ok(None);
        };
        let mut hash = lock(&entry.hash);
        let mut upload = lock(&entry.seen).clone();
        let Some(hash) = hash.as_mut().filter(|_| !upload.finished) else {
            return Ok(None);
        };
        let (held_at, received) = self.held(&upload)?;
        upload.received = received;
        let end = offset.saturating_add(bytes.len() as u64);
        if offset != received || end > upload.size || bytes.is_empty() {
            let accepted = end <= received && holds(&held_at, offset, bytes)?;
            return Ok(Some(AppendedUpload { accepted, upload }));
        }
        write_at_end(&held_at, offset, bytes)?;
        if hash.bytes == offset {
            hash.sha256.update(bytes);
            hash.bytes = end;
        }
        upload.received = end;
        upload.touched_at = now;
        *lock(&entry.seen) = upload.clone();
        self.save(&upload)?;
        Ok(Some(AppendedUpload {
            accepted: true,
            upload,
        }))
    }

    pub(super) fn finish(
        &self,
        session_id: &str,
        upload_id: &str,
        sha256: Option<&str>,
        now: i64,
    ) -> Result<FinishedUpload, StoreError> {
        let Some(entry) = self.find(session_id, upload_id)? else {
            return Ok(FinishedUpload::Unknown);
        };
        let mut hash = lock(&entry.hash);
        let Some(running) = hash.as_mut() else {
            return Ok(FinishedUpload::Unknown);
        };
        let mut upload = lock(&entry.seen).clone();
        let differs =
            |actual: &str| sha256.is_some_and(|asked| !asked.eq_ignore_ascii_case(actual));

        let attachment = match self.attachment(&upload)? {
            Some(attachment) if differs(&attachment.sha256) => {
                return Ok(FinishedUpload::Mismatch {
                    sha256: attachment.sha256,
                });
            }
            Some(attachment) => attachment,
            None if upload.finished => return Ok(FinishedUpload::Unknown),
            None => {
                let (held_at, received) = self.held(&upload)?;
                if received != upload.size {
                    upload.received = received;
                    return Ok(FinishedUpload::Incomplete { upload });
                }
                if upload.size == 0 {
                    // No chunk ever made the part.
                    write_at_end(&held_at, 0, &[])?;
                }
                running
                    .catch_up(&held_at, upload.size)
                    .map_err(|e| failed("read", &held_at, e))?;
                let actual = format!("{:x}", running.sha256.clone().finalize());
                if differs(&actual) {
                    self.remove(&upload)?;
                    *hash = None;
                    self.with_table(|table| table.uploads.remove(upload_id))?;
                    return Ok(FinishedUpload::Mismatch { sha256: actual });
                }
                let attachment = AttachmentMeta {
                    attachment_id: upload.attachment_id.clone(),
                    session_id: upload.session_id.clone(),
                    name: upload.name.clone(),
                    mime: upload.mime.clone(),
                    size: upload.size,
                    sha256: actual,
                    created_at: now,
                };
                let bin = self.attachment_path(&upload, "bin");
                if held_at != bin {
                    std::fs::rename(&held_at, &bin)
                        .fx::<Write<Sessions>>()
                        .map_err(|e| failed("rename", &held_at, e))?;
                }
                write_attachment_meta(&self.attachment_path(&upload, "json"), &attachment)?;
                attachment
            }
        };
        if !upload.finished {
            upload.finished = true;
            upload.received = upload.size;
            upload.touched_at = now;
            *lock(&entry.seen) = upload.clone();
            // The attachment is there whatever becomes of this file: read
            // back unfinished, the upload is told by its attachment.
            if let Err(e) = self.save(&upload) {
                tracing::warn!(upload_id, error = %e, "could not mark an upload finished");
            }
        }
        Ok(FinishedUpload::Done { attachment })
    }

    /// Remove the upload's files, the state last. The attachment of a
    /// finished one is not among them.
    fn remove(&self, upload: &StagedUpload) -> Result<(), StoreError> {
        remove_file(&self.part_path(upload))?;
        if length_of(&self.attachment_path(upload, "json"))?.is_none() {
            remove_file(&self.attachment_path(upload, "bin"))?;
        }
        remove_file(&self.state_path(upload))
    }

    pub(super) fn delete(&self, session_id: &str, upload_id: &str) -> Result<bool, StoreError> {
        let Some(entry) = self.find(session_id, upload_id)? else {
            return Ok(false);
        };
        let mut hash = lock(&entry.hash);
        let upload = lock(&entry.seen).clone();
        if hash.is_none() || upload.finished {
            return Ok(false);
        }
        self.remove(&upload)?;
        *hash = None;
        self.with_table(|table| table.uploads.remove(upload_id))?;
        Ok(true)
    }

    /// A file that cannot be removed is left for the next time, and stops no
    /// other.
    pub(super) fn delete_idle(&self, before: i64) -> Result<usize, StoreError> {
        let (entries, unreadable) = self.with_table(|table| {
            let entries: Vec<Arc<Entry>> = table.uploads.values().cloned().collect();
            (entries, table.unreadable.clone())
        })?;
        let mut removed = 0;
        for state in unreadable {
            match remove_unreadable(&state, before) {
                Ok(true) => {
                    self.with_table(|table| table.unreadable.retain(|left| *left != state))?;
                    removed += 1;
                }
                Ok(false) => {}
                Err(e) => tracing::warn!(error = %e, "could not remove an unreadable upload"),
            }
        }
        for entry in entries {
            let mut hash = match entry.hash.try_lock() {
                Ok(hash) => hash,
                Err(TryLockError::Poisoned(poison)) => poison.into_inner(),
                // In use, so not idle.
                Err(TryLockError::WouldBlock) => continue,
            };
            let upload = lock(&entry.seen).clone();
            if hash.is_none() || upload.touched_at >= before {
                continue;
            }
            if let Err(e) = self.remove(&upload) {
                tracing::warn!(upload_id = upload.upload_id, error = %e, "could not remove an idle upload");
                continue;
            }
            *hash = None;
            self.with_table(|table| table.uploads.remove(&upload.upload_id))?;
            removed += usize::from(!upload.finished);
        }
        Ok(removed)
    }

    /// Forget a session's uploads, before its folder is removed: whoever
    /// waits for one of them finds it gone instead of making files again.
    pub(super) fn forget_session(&self, session_id: &str) -> Result<(), StoreError> {
        let gone: Vec<Arc<Entry>> = self.with_table(|table| {
            table
                .uploads
                .extract_if(|_, entry| lock(&entry.seen).session_id == session_id)
                .map(|(_, entry)| entry)
                .collect()
        })?;
        for entry in gone {
            *lock(&entry.hash) = None;
        }
        Ok(())
    }
}

impl StagedUpload {
    /// Whether both were started for the same file, by what a client said.
    fn same_file(&self, other: &Self) -> bool {
        self.asked_name == other.asked_name && self.mime == other.mime && self.size == other.size
    }
}

impl Table {
    fn insert(&mut self, upload: StagedUpload) {
        self.uploads
            .insert(upload.upload_id.clone(), Entry::new(upload));
    }
}

impl Entry {
    fn new(upload: StagedUpload) -> Arc<Self> {
        Arc::new(Self {
            seen: Mutex::new(upload),
            hash: Mutex::new(Some(RunningHash::default())),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An upload lies in the folder of its session's attachments, which for
    /// these two ids is not the id itself: that would be another folder.
    #[test]
    fn an_upload_of_a_session_named_dot_or_dot_dot_stays_in_its_own_folder() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("attachments");
        for (session_id, id, folder) in [(".", "u_1", "%2E"), ("..", "u_2", "%2E%2E")] {
            let uploads = Uploads::new(root.clone());
            let upload = StagedUpload {
                upload_id: id.into(),
                session_id: session_id.into(),
                attachment_id: "a_1".into(),
                name: "n.txt".into(),
                asked_name: "n.txt".into(),
                client_key: None,
                mime: "text/plain".into(),
                size: 4,
                received: 0,
                touched_at: 1,
                finished: false,
            };
            uploads.stage(&upload).unwrap();
            assert!(root.join(folder).join(format!("{id}.upload")).is_file());
            // Found again by who starts anew on the same folder.
            let restarted = Uploads::new(root.clone());
            assert!(restarted.find(session_id, id).unwrap().is_some());
        }
    }

    /// A call that found the upload just before its session was deleted, and
    /// waited its turn, must not write into the removed folder.
    #[test]
    fn a_forgotten_upload_is_gone_for_who_already_held_it() {
        let dir = tempfile::tempdir().unwrap();
        let uploads = Uploads::new(dir.path().to_path_buf());
        for session_id in ["s_1", "s_2"] {
            let upload = StagedUpload {
                upload_id: format!("u_{session_id}"),
                session_id: session_id.into(),
                attachment_id: "a_1".into(),
                name: "n.txt".into(),
                asked_name: "n.txt".into(),
                client_key: None,
                mime: "text/plain".into(),
                size: 4,
                received: 0,
                touched_at: 1,
                finished: false,
            };
            uploads.stage(&upload).unwrap();
        }
        let gone = uploads.find("s_1", "u_s_1").unwrap().unwrap();
        let other = uploads.find("s_2", "u_s_2").unwrap().unwrap();
        uploads.forget_session("s_1").unwrap();
        assert!(lock(&gone.hash).is_none());
        assert!(lock(&other.hash).is_some());
        assert_eq!(uploads.staged(None).unwrap().len(), 1);
    }
}
