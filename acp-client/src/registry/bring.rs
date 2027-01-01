//! Brings a program onto this computer: exactly the one a person said yes
//! to, or nothing.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Duration;

use sha2::{Digest, Sha256};
use tokio::sync::mpsc;
use tokio::time::timeout;

use super::check;
use super::fetch::Fetch;
use super::page::{Program, without_query};
use super::seal::Seal;
use super::unpack::{Form, GivenUp, Limits, remove, unpack};

pub(super) const MAX_DOWNLOAD: u64 = 1_500 << 20;
pub(super) const DOWNLOAD_TIME: Duration = Duration::from_secs(30 * 60);

/// A folder that goes, with all that is in it, unless it is kept.
pub(super) struct Unfinished {
    at: PathBuf,
    given_up: GivenUp,
}

/// A program that arrived, and what it was right after it was unpacked.
pub(super) struct Arrived {
    pub(super) new: Unfinished,
    pub(super) seal: Seal,
}

impl Unfinished {
    pub(super) fn new(beside: &Path) -> Result<Self, String> {
        let at = beside.join(format!(".new-{}", uuid::Uuid::new_v4().simple()));
        let made = fs::create_dir_all(beside).and_then(|()| private_folder(&at));
        made.map_err(|e| format!("Could not make a folder for the download: {e}."))?;
        Ok(Self {
            at,
            given_up: GivenUp::default(),
        })
    }

    /// The folder itself, where more than the program can be: all but
    /// [`Unfinished::files`] goes in any case.
    pub(super) fn at(&self) -> &Path {
        &self.at
    }

    /// The unpacked program.
    pub(super) fn files(&self) -> PathBuf {
        self.at.join("files")
    }
}

impl Drop for Unfinished {
    fn drop(&mut self) {
        // An unpacking that still runs ends, rather than fill it again.
        self.given_up.store(true, Ordering::Relaxed);
        if let Err(error) = remove(&self.at) {
            tracing::warn!(%error, folder = %self.at.display(), "could not remove an unfinished download");
        }
    }
}

#[cfg(unix)]
pub(super) fn private_folder(at: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    fs::DirBuilder::new().mode(0o700).create(at)
}

#[cfg(not(unix))]
pub(super) fn private_folder(at: &Path) -> std::io::Result<()> {
    fs::create_dir(at)
}

/// Downloads `program`, holds it against its page and unpacks it beside the
/// folder it is meant for. `progress` hears how many bytes are here.
pub(super) async fn bring(
    fetch: &dyn Fetch,
    program: &Program,
    progress: &(dyn Fn(u64) + Send + Sync),
) -> Result<Arrived, String> {
    let sum = program
        .sha256
        .as_deref()
        .filter(|sum| check::is_sha256(sum));
    let sum = sum.ok_or("Its publisher names no checksum.")?;
    let form = Form::of(&program.address).ok_or("iii can't unpack this kind of file.")?;
    let command = program.command.first().ok_or("It names no program.")?;
    let beside = Path::new(&program.folder).parent();
    let unfinished = Unfinished::new(beside.ok_or("It has no folder to go to.")?)?;
    let archive = unfinished.at.join("download");

    let max = program.size.unwrap_or(MAX_DOWNLOAD).min(MAX_DOWNLOAD);
    let (sink, written) = file(archive.clone())?;
    let download = fetch.save(&program.address, max, sink, progress);
    let seen = timeout(DOWNLOAD_TIME, download).await;
    let seen = seen.map_err(|_| "The download took too long.")??;
    let (size, got) = written.await.map_err(|e| e.to_string())??;

    // Every answer below ends the install: nothing is kept, and there is no
    // way past it.
    if program.ends_at.as_deref() != Some(without_query(&seen.address).as_str()) {
        return Err("The download came from another address than the page showed.".into());
    }
    if program.size.is_some_and(|shown| shown != size) {
        return Err("The download has another size than the page showed.".into());
    }
    if got != sum {
        return Err("The download doesn't match its checksum, so it isn't what its publisher released, or was changed on the way.".into());
    }

    let (files, command) = (unfinished.files(), command.clone());
    let given_up = unfinished.given_up.clone();
    let unpacked = tokio::task::spawn_blocking(move || {
        private_folder(&files).map_err(|e| format!("Could not make a folder: {e}."))?;
        let limits = Limits::default();
        unpack(&archive, form, &files, &command, limits, &given_up)?;
        let seal = Seal::of(&files).map_err(|e| format!("Could not read the program: {e}."))?;
        let removed = fs::remove_file(&archive);
        removed.map_err(|e| format!("Could not remove the download: {e}."))?;
        Ok::<_, String>(seal)
    });
    let seal = unpacked.await.map_err(|e| e.to_string())??;
    Ok(Arrived {
        new: unfinished,
        seal,
    })
}

/// The size and the checksum of what was written.
type Written = tokio::task::JoinHandle<Result<(u64, String), String>>;

/// Writes what comes through the channel to a new file, and counts its
/// checksum, off the threads that serve everything else.
fn file(at: PathBuf) -> Result<(mpsc::Sender<Vec<u8>>, Written), String> {
    let mut new = OpenOptions::new();
    new.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut new, 0o600);
    let failed = |e: std::io::Error| format!("Could not write the download: {e}.");
    let mut to = new.open(at).map_err(failed)?;
    let (sink, mut chunks) = mpsc::channel::<Vec<u8>>(16);
    let written = tokio::task::spawn_blocking(move || {
        let (mut size, mut sum) = (0, Sha256::new());
        while let Some(chunk) = chunks.blocking_recv() {
            to.write_all(&chunk).map_err(failed)?;
            sum.update(&chunk);
            size += chunk.len() as u64;
        }
        to.sync_all().map_err(failed)?;
        Ok((size, format!("{:x}", sum.finalize())))
    });
    Ok((sink, written))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::registry::fetch::Seen;

    use std::collections::BTreeMap;
    use std::sync::Mutex;

    /// A publisher's server that sends `body`, in two parts.
    struct Server {
        body: Vec<u8>,
        ends_at: &'static str,
        fails: bool,
    }

    const ENDS_AT: &str = "https://files.example.com/agent";

    fn server(body: &[u8]) -> Server {
        Server {
            body: body.to_vec(),
            ends_at: "https://files.example.com/agent?signature=2",
            fails: false,
        }
    }

    #[async_trait::async_trait]
    impl Fetch for Server {
        async fn get(&self, _: &str, _: usize) -> Result<Vec<u8>, String> {
            unreachable!("a download is saved")
        }

        async fn look(&self, _: &str) -> Result<Seen, String> {
            unreachable!("the page asked before")
        }

        async fn save(
            &self,
            _: &str,
            _: u64,
            to: mpsc::Sender<Vec<u8>>,
            progress: &(dyn Fn(u64) + Send + Sync),
        ) -> Result<Seen, String> {
            let half = self.body.len() / 2;
            for part in [&self.body[..half], &self.body[half..]] {
                to.send(part.to_vec()).await.map_err(|e| e.to_string())?;
                progress(part.len() as u64);
                if self.fails {
                    return Err("The connection failed.".into());
                }
            }
            Ok(Seen {
                address: self.ends_at.into(),
                size: None,
            })
        }
    }

    const BODY: &[u8] = b"#!/bin/sh\necho made up\n";

    fn program(folder: &Path) -> Program {
        Program {
            address: "https://example.com/agent".into(),
            ends_at: Some(ENDS_AT.into()),
            size: Some(BODY.len() as u64),
            sha256: Some(format!("{:x}", Sha256::digest(BODY))),
            npm: None,
            folder: folder.join("made-up/1.2.3").display().to_string(),
            command: vec!["agent".into()],
            env: BTreeMap::new(),
        }
    }

    /// Nothing is left of an install that failed.
    fn is_empty(folder: &Path) -> bool {
        let made = fs::read_dir(folder.join("made-up"));
        made.map_or(true, |mut left| left.next().is_none())
    }

    #[tokio::test]
    async fn the_program_of_the_page_arrives() {
        let dir = tempfile::tempdir().unwrap();
        let heard = Mutex::new(0_u64);
        let hear = |bytes: u64| *heard.lock().unwrap() += bytes;
        let new = bring(&server(BODY), &program(dir.path()), &hear).await;
        let Arrived { new, seal } = new.unwrap();
        assert!(seal.holds(&new.files()).unwrap());
        assert_eq!(fs::read(new.files().join("agent")).unwrap(), BODY);
        assert_eq!(*heard.lock().unwrap(), BODY.len() as u64);
        // Only the program: the download itself is gone.
        assert_eq!(fs::read_dir(&new.at).unwrap().count(), 1);
        // Not kept, it goes.
        drop(new);
        assert!(is_empty(dir.path()));
    }

    #[tokio::test]
    async fn anything_else_than_the_page_showed_leaves_nothing() {
        let other = b"#!/bin/sh\necho made XX\n";
        assert_eq!(other.len(), BODY.len());
        let elsewhere = Server {
            ends_at: "https://elsewhere.example.com/agent",
            ..server(BODY)
        };
        let breaks = Server {
            fails: true,
            ..server(BODY)
        };
        for (server, why) in [
            (server(other), "checksum"),
            (server(&BODY[..9]), "another size"),
            (elsewhere, "another address"),
            (breaks, "The connection failed."),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let failed = bring(&server, &program(dir.path()), &|_| {}).await;
            let failed = failed.err().expect(why);
            assert!(failed.contains(why), "{failed}");
            assert!(is_empty(dir.path()), "{why}");
        }
    }

    #[tokio::test]
    async fn without_a_checksum_nothing_is_asked_for() {
        let dir = tempfile::tempdir().unwrap();
        for sum in [None, Some(String::new()), Some("0123".into())] {
            let mut program = program(dir.path());
            program.sha256 = sum;
            assert!(bring(&server(BODY), &program, &|_| {}).await.is_err());
        }
        assert!(is_empty(dir.path()));
    }
}
