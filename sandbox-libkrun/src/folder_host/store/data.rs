// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! The only objects a publisher can construct are named byte strings. It has
//! no directory, link, import, state designation, mount or descriptor operation.
use super::{Owner, denied, lock};
use iii_filesystem::FlatRead;
use nix::{
    fcntl::{OFlag, openat},
    sys::stat::Mode,
};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    ffi::OsStr,
    fs::File,
    io::{self, Read},
    os::unix::{ffi::OsStrExt, fs::FileExt},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

pub(super) const MAX_NOTES: usize = 256;
pub(super) const MAX_SIZE: usize = 1024 * 1024;
const MAX_DATA: usize = 16 * 1024 * 1024;
const MAX_IMAGE: usize = 8 + MAX_NOTES * (255 + 5) + MAX_DATA;

#[derive(Default)]
struct Notes {
    files: BTreeMap<Vec<u8>, Note>,
    disk: Option<Disk>,
}
struct Note {
    node: u64,
    bytes: Vec<u8>,
}
struct Disk {
    file: File,
    head: Option<Checkpoint>,
    receipt: Option<File>,
}

fn name_ok(name: &[u8]) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && !matches!(name, b"." | b"..")
        && !name.eq_ignore_ascii_case(b".iii")
        && !name.contains(&b'/')
        && !name.contains(&0)
}
fn absent() -> io::Error {
    io::ErrorKind::NotFound.into()
}
impl Notes {
    fn healthy(&self) -> io::Result<()> {
        if self.disk.as_ref().is_some_and(|d| d.head.is_none()) {
            return Err(denied("live-dir-v1: note persistence failed"));
        }
        Ok(())
    }
    fn commit(&mut self) -> io::Result<()> {
        let Some(disk) = &mut self.disk else {
            return Ok(());
        };
        // Never publish a partially persisted edit. Fail closed after any I/O
        // error; a torn write may cost availability, never a new authorization.
        disk.head = None;
        let mut image = b"iiiNote1".to_vec();
        for (name, note) in &self.files {
            image.push(name.len() as u8);
            image.extend_from_slice(name);
            image.extend_from_slice(&(note.bytes.len() as u32).to_be_bytes());
            image.extend_from_slice(&note.bytes);
        }
        disk.file.write_all_at(&image, 0)?;
        disk.file.set_len(image.len() as u64)?;
        disk.file.sync_all()?;
        let head = Checkpoint(Sha256::digest(&image).into());
        if let Some(receipt) = &disk.receipt {
            head.save(receipt)?;
        }
        disk.head = Some(head);
        Ok(())
    }
    fn create(&mut self, name: &[u8]) -> io::Result<u64> {
        if !name_ok(name) {
            return Err(denied("invalid note name"));
        }
        if self.files.contains_key(name) {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        if self.files.len() >= MAX_NOTES {
            return Err(io::ErrorKind::StorageFull.into());
        }
        // No unlink/replacement. IDs stay bounded and are never recycled within a grant.
        let node = self.files.len() as u64 + 2;
        self.files.insert(
            name.to_vec(),
            Note {
                node,
                bytes: Vec::new(),
            },
        );
        Ok(node)
    }
    fn note(&self, node: u64) -> io::Result<&Note> {
        self.files
            .values()
            .find(|n| n.node == node)
            .ok_or_else(absent)
    }
    fn check_growth(&self, old: usize, new: usize) -> io::Result<()> {
        if new > old
            && self.files.values().map(|n| n.bytes.len()).sum::<usize>() + (new - old) > MAX_DATA
        {
            return Err(io::ErrorKind::StorageFull.into());
        }
        Ok(())
    }
    fn note_mut(&mut self, node: u64) -> io::Result<&mut Note> {
        self.files
            .values_mut()
            .find(|n| n.node == node)
            .ok_or_else(absent)
    }
}

#[derive(Clone, Default)]
pub(in crate::folder_host) struct Publisher(Arc<Mutex<Notes>>);
impl Publisher {
    fn change<T>(&self, f: impl FnOnce(&mut Notes) -> io::Result<T>) -> io::Result<T> {
        let mut notes = lock(&self.0)?;
        notes.healthy()?;
        let result = f(&mut notes)?;
        notes.commit()?;
        Ok(result)
    }
    pub(in crate::folder_host) fn create(&self, name: &[u8]) -> io::Result<u64> {
        self.change(|n| n.create(name))
    }
    pub(in crate::folder_host) fn truncate(&self, node: u64, len: u64) -> io::Result<()> {
        if len > MAX_SIZE as u64 {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        self.change(|n| {
            n.check_growth(n.note(node)?.bytes.len(), len as usize)?;
            n.note_mut(node)?.bytes.resize(len as usize, 0);
            Ok(())
        })
    }
    pub(in crate::folder_host) fn write(
        &self,
        node: u64,
        offset: u64,
        data: &[u8],
    ) -> io::Result<()> {
        let end = offset
            .checked_add(data.len() as u64)
            .filter(|n| *n <= MAX_SIZE as u64)
            .ok_or(io::ErrorKind::FileTooLarge)? as usize;
        self.change(|n| {
            let old = n.note(node)?.bytes.len();
            if !data.is_empty() {
                n.check_growth(old, end)?;
                let note = n.note_mut(node)?;
                if note.bytes.len() < end {
                    note.bytes.resize(end, 0);
                }
                note.bytes[offset as usize..end].copy_from_slice(data);
            }
            Ok(())
        })
    }
    pub(super) fn healthy(&self) -> io::Result<()> {
        lock(&self.0)?.healthy()
    }
    pub(super) fn durable(&self) -> io::Result<Checkpoint> {
        lock(&self.0)?
            .disk
            .as_ref()
            .and_then(|d| d.head)
            .ok_or_else(|| denied("no committed persistent note store"))
    }
    pub(super) fn reader(&self, closed: Arc<AtomicBool>) -> Reader {
        Reader {
            data: self.clone(),
            closed,
            proof: None,
        }
    }
}

pub(super) struct Reader {
    data: Publisher,
    closed: Arc<AtomicBool>,
    pub(super) proof: Option<Arc<super::session::Proof>>,
}
impl Reader {
    fn access<T>(&self, f: impl FnOnce(&Notes) -> io::Result<T>) -> io::Result<T> {
        let notes = lock(&self.data.0)?;
        if self.closed.load(Ordering::Acquire) {
            return Err(denied("lease revoked"));
        }
        if let Some(proof) = &self.proof {
            proof.check()?;
        }
        notes.healthy()?;
        f(&notes)
    }
}
impl FlatRead for Reader {
    fn list(&mut self) -> io::Result<Vec<(u64, Vec<u8>)>> {
        self.access(|notes| {
            let mut entries: Vec<_> = notes
                .files
                .iter()
                .map(|(name, n)| (n.node, name.clone()))
                .collect();
            entries.sort_unstable_by_key(|e| e.0);
            Ok(entries)
        })
    }
    fn lookup(&mut self, name: &[u8]) -> io::Result<(u64, u64)> {
        self.access(|notes| {
            let n = notes.files.get(name).ok_or_else(absent)?;
            Ok((n.node, n.bytes.len() as u64))
        })
    }
    fn size(&mut self, node: u64) -> io::Result<u64> {
        self.access(|notes| {
            if node == 1 {
                Ok(0)
            } else {
                Ok(notes.note(node)?.bytes.len() as u64)
            }
        })
    }
    fn bytes(&mut self, node: u64, offset: u64, count: u32) -> io::Result<Vec<u8>> {
        self.access(|notes| {
            let data = &notes.note(node)?.bytes;
            let start = offset.min(data.len() as u64) as usize;
            Ok(data[start..][..(count as usize).min(data.len() - start)].to_vec())
        })
    }
}

/// Retain this digest in trusted launcher state, separately from the image.
/// NOT policy evidence. Recovery always creates fresh pins with no enrolled run.
#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
pub(in crate::folder_host) struct Checkpoint([u8; 32]);
impl Checkpoint {
    pub(super) fn load(file: &File) -> io::Result<Self> {
        let mut digest = [0; 32];
        if file.metadata()?.len() != digest.len() as u64 {
            return Err(denied("invalid checkpoint"));
        }
        file.read_exact_at(&mut digest, 0)?;
        Ok(Self(digest))
    }
    pub(super) fn save(self, file: &File) -> io::Result<()> {
        file.write_all_at(&self.0, 0)?;
        file.set_len(32)?;
        file.sync_all()
    }
}
impl Owner {
    pub(super) fn resume_writes(
        &self,
        file: File,
        receipt: File,
        head: Checkpoint,
    ) -> io::Result<()> {
        lock(&self.data.0)?.disk = Some(Disk {
            file,
            receipt: Some(receipt),
            head: Some(head),
        });
        Ok(())
    }
    /// Write through to a NEW file under a pinned workspace directory. Neither
    /// existing files nor symlinks are opened. Independent disk writers can
    /// damage availability, not change the live object graph or forge recovery.
    pub(in crate::folder_host) fn persist_new(
        &self,
        parent: &File,
        name: &OsStr,
    ) -> io::Result<()> {
        if !name_ok(name.as_bytes()) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let mut notes = lock(&self.data.0)?;
        if notes.disk.is_some() {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        let file = openat(
            parent,
            name,
            OFlag::O_CLOEXEC | OFlag::O_CREAT | OFlag::O_EXCL | OFlag::O_NOFOLLOW | OFlag::O_RDWR,
            Mode::S_IRUSR | Mode::S_IWUSR,
        )?
        .into();
        notes.disk = Some(Disk {
            file,
            head: None,
            receipt: None,
        });
        parent.sync_all()?;
        notes.commit()
    }
    pub(in crate::folder_host) fn checkpoint(&self) -> io::Result<Checkpoint> {
        self.data.durable()
    }
    pub(in crate::folder_host) fn recover(
        scratch: &File,
        file: &File,
        checkpoint: Checkpoint,
    ) -> io::Result<Self> {
        let meta = file.metadata()?;
        if !meta.is_file() || meta.len() > MAX_IMAGE as u64 {
            return Err(denied("invalid note image"));
        }
        let mut image = vec![0; meta.len() as usize];
        file.read_exact_at(&mut image, 0)?;
        if !image.starts_with(b"iiiNote1")
            || <[u8; 32]>::from(Sha256::digest(&image)) != checkpoint.0
        {
            return Err(denied("note image does not match the trusted checkpoint"));
        }
        let mut input = &image[8..];
        let mut notes = Notes::default();
        while !input.is_empty() {
            let mut len = [0];
            input.read_exact(&mut len)?;
            let mut name = vec![0; len[0] as usize];
            input.read_exact(&mut name)?;
            let node = notes.create(&name)?;
            let mut size = [0; 4];
            input.read_exact(&mut size)?;
            let size = u32::from_be_bytes(size) as usize;
            if size > MAX_SIZE || size > input.len() {
                return Err(denied("invalid note length"));
            }
            notes.check_growth(0, size)?;
            let (data, rest) = input.split_at(size);
            notes.note_mut(node)?.bytes = data.to_vec();
            input = rest;
        }
        Self::with_data(scratch, Publisher(Arc::new(Mutex::new(notes))))
    }
}
