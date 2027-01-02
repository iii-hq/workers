//! Small notes on the disk that a crash can't leave half written.

use std::fs::File;
use std::io::{Error, ErrorKind, Write as _};
use std::path::Path;

use serde::Serialize;
use serde::de::DeserializeOwned;

/// `None` when there is no such file yet.
pub(crate) fn read<T: DeserializeOwned>(file: &Path) -> Result<Option<T>, Error> {
    match std::fs::read(file) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|_| ErrorKind::InvalidData.into()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// The old one stays until the new one is whole, and on the disk. An error says
/// that the old one is still there.
pub(crate) fn write<T: Serialize>(file: &Path, notes: &T) -> Result<(), Error> {
    let bytes = serde_json::to_vec(notes)?;
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let new = file.with_extension("new");
    let mut whole = File::create(&new)?;
    whole.write_all(&bytes)?;
    whole.sync_all()?;
    std::fs::rename(&new, file)?;
    // Not every file system can do that for a folder. The note is whole anyway.
    if let Some(folder) = file.parent().and_then(|folder| File::open(folder).ok()) {
        let _ = folder.sync_all();
    }
    Ok(())
}
