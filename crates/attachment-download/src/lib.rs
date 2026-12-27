//! Saves a conversation's attachment to a file for an agent to read. A stored
//! one comes from session-manager a piece at a time (`session::get-attachment`
//! with `offset` and `length`), so a file of 200 MiB is never whole in memory,
//! and is checked against the size and the SHA-256 session-manager gives. An
//! older session-manager answers the whole file at once: that is its only
//! piece.

use std::fmt::Display;
use std::fs::File;
use std::future::Future;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub const GET_ATTACHMENT: &str = "session::get-attachment";

/// How long to wait for one answer of [`GET_ATTACHMENT`].
pub const TIMEOUT_MS: u64 = 30_000;

/// The bytes asked for at a time, the most session-manager answers.
pub const PIECE: u64 = 8 * 1024 * 1024;

/// How often a piece is asked for before giving up.
const TRIES: u32 = 3;

/// The wait before a piece is asked for again, times the tries so far: in all,
/// long enough for a session-manager that restarts to come back.
const TRY_AGAIN_AFTER: Duration = Duration::from_secs(1);

/// Why an attachment is not on the disk.
#[derive(Debug, Clone, PartialEq)]
pub enum NotSaved {
    /// The disk, or the user's share of it, is full.
    NoSpace,
    Failed(String),
}

impl Display for NotSaved {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NotSaved::NoSpace => f.write_str("the disk is full"),
            NotSaved::Failed(why) => f.write_str(why),
        }
    }
}

impl From<String> for NotSaved {
    fn from(why: String) -> Self {
        NotSaved::Failed(why)
    }
}

impl From<std::io::Error> for NotSaved {
    fn from(error: std::io::Error) -> Self {
        match error.kind() {
            ErrorKind::StorageFull | ErrorKind::QuotaExceeded => NotSaved::NoSpace,
            _ => NotSaved::Failed(error.to_string()),
        }
    }
}

/// Removes the file it names when dropped.
#[derive(Debug)]
struct TempFile(PathBuf);

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// An attachment whole on the disk, in a temporary file that is removed when
/// this is dropped: rename it, or link it under its name.
#[derive(Debug)]
pub struct Saved {
    temp: TempFile,
    /// What session-manager says of a stored one: `name`, `mime`, `size`,
    /// `sha256`.
    pub attachment: Value,
}

impl Saved {
    pub fn path(&self) -> &Path {
        &self.temp.0
    }

    /// Moves it to `path`, on the same disk.
    pub fn rename(self, path: &Path) -> Result<(), NotSaved> {
        Ok(std::fs::rename(self.path(), path)?)
    }
}

/// Saves the bytes of an attachment that a message carries to the new file
/// `temp`, which only this user can read. No file is left when it fails.
pub fn save(temp: PathBuf, bytes: &[u8]) -> Result<Saved, NotSaved> {
    Partial::create(temp)?.write(bytes)?.finish(Value::Null)
}

/// Saves a stored attachment, as [`save`] does; `temp` is asked for the file
/// once there is something to write. `call` sends a payload to
/// [`GET_ATTACHMENT`]. No file is left when the future is dropped halfway
/// either.
pub async fn download<T, C, A, E>(
    session_id: &str,
    attachment_id: &str,
    temp: T,
    call: C,
) -> Result<Saved, NotSaved>
where
    T: FnOnce() -> Result<PathBuf, NotSaved>,
    C: Fn(Value) -> A,
    A: Future<Output = Result<Value, E>>,
    E: Display,
{
    let read = |offset: u64| {
        call(json!({
            "session_id": session_id, "attachment_id": attachment_id,
            "offset": offset, "length": PIECE,
        }))
    };
    fill(|| Ok(Partial::create(temp()?)?), read).await
}

async fn fill<R, A, E>(
    create: impl FnOnce() -> Result<Partial, NotSaved>,
    read: R,
) -> Result<Saved, NotSaved>
where
    R: Fn(u64) -> A,
    A: Future<Output = Result<Value, E>>,
    E: Display,
{
    let mut piece = next_piece(&read, 0).await?;
    let mut partial = create()?;
    loop {
        let bytes = std::mem::take(&mut piece.bytes);
        partial = blocking(move || partial.write(&bytes)).await?;
        if piece.end >= piece.size {
            break;
        }
        piece = next_piece(&read, piece.end).await?;
    }
    let attachment = piece.attachment;
    blocking(move || partial.finish(attachment)).await
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, NotSaved> + Send + 'static,
) -> Result<T, NotSaved> {
    let done = tokio::task::spawn_blocking(work).await;
    done.unwrap_or_else(|error| Err(NotSaved::Failed(error.to_string())))
}

/// The piece at `offset`, asked for again when it fails.
async fn next_piece<A, E>(read: impl Fn(u64) -> A, offset: u64) -> Result<Piece, NotSaved>
where
    A: Future<Output = Result<Value, E>>,
    E: Display,
{
    let mut tries = 1;
    loop {
        let answer = read(offset).await.map_err(|error| error.to_string());
        if answer == Ok(Value::Null) {
            return Err(NotSaved::Failed("session-manager does not have it".into()));
        }
        match answer.and_then(|answer| Piece::of(answer, offset)) {
            Ok(piece) => return Ok(piece),
            Err(why) if tries == TRIES => return Err(NotSaved::Failed(why)),
            Err(_) => tokio::time::sleep(TRY_AGAIN_AFTER * tries).await,
        }
        tries += 1;
    }
}

struct Piece {
    attachment: Value,
    bytes: Vec<u8>,
    /// Where it ends in the file.
    end: u64,
    /// The size of the whole file.
    size: u64,
}

impl Piece {
    /// The piece an answer has, when it is the one at `offset`. One may be
    /// shorter than what was asked for, but not empty before the file's end.
    fn of(mut answer: Value, offset: u64) -> Result<Piece, String> {
        // No `offset`: the whole file, from an older session-manager.
        let at = answer["offset"].as_u64().unwrap_or(0);
        let data = answer["data"].as_str().ok_or("the answer has no bytes")?;
        let bytes = STANDARD.decode(data).map_err(|error| error.to_string())?;
        let attachment = answer.get_mut("attachment").map(Value::take);
        let attachment = attachment.unwrap_or_default();
        let end = at + bytes.len() as u64;
        let size = attachment["size"].as_u64().unwrap_or(end);
        if at != offset || end > size || (bytes.is_empty() && end < size) {
            return Err(format!(
                "asked for the bytes from {offset} on, got {at} to {end} of {size}"
            ));
        }
        Ok(Piece {
            attachment,
            bytes,
            end,
            size,
        })
    }
}

/// The part of the file that is on the disk so far.
struct Partial {
    // Closed before `temp` removes it.
    file: File,
    temp: TempFile,
    hash: Sha256,
}

impl Partial {
    fn create(path: PathBuf) -> std::io::Result<Partial> {
        let mut options = File::options();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        Ok(Partial {
            file: options.open(&path)?,
            temp: TempFile(path),
            hash: Sha256::new(),
        })
    }

    fn write(mut self, bytes: &[u8]) -> Result<Partial, NotSaved> {
        self.file.write_all(bytes)?;
        self.hash.update(bytes);
        Ok(self)
    }

    fn finish(self, attachment: Value) -> Result<Saved, NotSaved> {
        let hash = format!("{:x}", self.hash.finalize());
        if attachment["sha256"].as_str().is_some_and(|sha| sha != hash) {
            return Err(NotSaved::Failed(
                "its bytes are not the ones session-manager stored".into(),
            ));
        }
        // Some disks say only here that they are full.
        self.file.sync_all()?;
        Ok(Saved {
            temp: self.temp,
            attachment,
        })
    }
}

#[cfg(test)]
mod tests;
