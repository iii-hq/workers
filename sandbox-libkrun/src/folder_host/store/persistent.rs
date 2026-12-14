// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

use super::{Owner, data::Checkpoint, denied, placement};
use nix::{
    fcntl::{OFlag, openat},
    sys::stat::Mode,
};
use std::{
    fs::File,
    io,
    num::NonZeroU64,
    os::unix::fs::{FileExt, MetadataExt},
};

const STATE: &str = "/iii-note-state";
fn entry(parent: &File, name: &str, new: bool) -> io::Result<File> {
    let mut flags = OFlag::O_RDWR | OFlag::O_NONBLOCK | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC;
    if new {
        flags |= OFlag::O_EXCL | OFlag::O_CREAT;
    }
    let file: File = openat(parent, name, flags, Mode::S_IRUSR | Mode::S_IWUSR)?.into();
    let m = file.metadata()?;
    if !m.is_file()
        || m.nlink() != 1
        || m.uid() != parent.metadata()?.uid()
        || m.mode() & 0o077 != 0
        || m.dev() != parent.metadata()?.dev()
    {
        return Err(denied("not a private store file"));
    }
    Ok(file)
}

pub(super) struct Persistent {
    pub(super) owner: Owner,
    _lock: File,
}
impl Persistent {
    pub(super) fn open() -> io::Result<Self> {
        let dir = placement::directory(STATE)?;
        let m = dir.metadata()?;
        // The root-owned, non-writable / was checked before opening this direct child.
        if m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o7777 != 0o700 {
            return Err(denied("publisher state must be private to the service"));
        }
        Self::in_directory(dir)
    }
    fn in_directory(dir: File) -> io::Result<Self> {
        placement::exclusive(&dir)?;
        let (owner, epoch, generation) = match entry(&dir, "epoch", false) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                // O_EXCL for ALL three: no partial installation becomes a fresh store.
                let epoch = entry(&dir, "epoch", true)?;
                let receipt = entry(&dir, "checkpoint", true)?;
                let owner = Owner::provision(&dir)?;
                owner.persist_new(&dir, "image".as_ref())?;
                let image = entry(&dir, "image", false)?;
                let checkpoint = owner.checkpoint()?;
                checkpoint.save(&receipt)?;
                owner.resume_writes(image, receipt, checkpoint)?;
                (owner, epoch, NonZeroU64::MIN)
            }
            Ok(epoch) => {
                let image = entry(&dir, "image", false)?;
                let receipt = entry(&dir, "checkpoint", false)?;
                let checkpoint = Checkpoint::load(&receipt)?;
                let owner = Owner::recover(&dir, &image, checkpoint)?;
                owner.resume_writes(image, receipt, checkpoint)?;
                let mut bytes = [0; 16];
                epoch.read_exact_at(&mut bytes, 0)?;
                let prev = u64::from_be_bytes(bytes[..8].try_into().map_err(io::Error::other)?);
                if epoch.metadata()?.len() != 16 || prev == 0 || bytes[8..] != (!prev).to_be_bytes()
                {
                    return Err(denied("invalid publisher epoch"));
                }
                let generation = prev
                    .checked_add(1)
                    .and_then(NonZeroU64::new)
                    .ok_or_else(|| denied("publisher epochs exhausted"))?;
                (owner, epoch, generation)
            }
            Err(e) => return Err(e),
        };
        let g = generation.get();
        let mut bytes = [0; 16];
        bytes[..8].copy_from_slice(&g.to_be_bytes());
        bytes[8..].copy_from_slice(&(!g).to_be_bytes());
        epoch.write_all_at(&bytes, 0)?;
        epoch.sync_all()?;
        dir.sync_all()?;
        super::lock(&owner.policy)?.generation = generation;
        Ok(Self { owner, _lock: dir })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iii_filesystem::FlatRead;
    #[test]
    fn committed_edits_survive_restart_without_replaying_authority() {
        const EXACT: &str = "folder_host::store::persistent::tests::committed_edits_survive_restart_without_replaying_authority";
        const ISOLATED: &str = "III_TEST_PERSISTENCE_ISOLATED";
        if std::env::var_os(ISOLATED).is_none() {
            // flock belongs to the open file description. A parallel test can
            // fork while the lock is held; CLOEXEC releases its copy only at
            // exec. Create the store in a fresh test process with no siblings
            // sharing its descriptor table. Do not retry a failed acquisition.
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", EXACT, "--test-threads=1"])
                .env_clear()
                .env(ISOLATED, "1")
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success() && stdout.contains("test result: ok. 1 passed; 0 failed;"),
                "isolated persistence test: {stdout}{}",
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let open = || Persistent::in_directory(File::open(tmp.path()).unwrap());
        let first = open().unwrap();
        assert_eq!(open().err().unwrap().kind(), io::ErrorKind::WouldBlock);
        let old = first.owner.generation().unwrap();
        let data = first.owner.publisher();
        let node = data.create(b"notes").unwrap();
        data.write(node, 65536, b"after 64KiB").unwrap();
        drop(data);
        drop(first);
        let second = open().unwrap();
        assert!(second.owner.generation().unwrap() > old);
        let data = second.owner.publisher();
        let mut r = data.reader(Default::default());
        let (n, _) = r.lookup(b"notes").unwrap();
        assert_eq!(r.bytes(n, 65536, 16).unwrap(), b"after 64KiB");
        data.write(n, 0, b"two").unwrap();
        drop(data);
        drop(second);
        drop(open().unwrap());
        std::fs::write(tmp.path().join("checkpoint"), [0; 32]).unwrap();
        assert_eq!(
            open().err().unwrap().kind(),
            io::ErrorKind::PermissionDenied
        );
    }
}
