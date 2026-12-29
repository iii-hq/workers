// Ported from T3 Code. Copyright (c) 2026 T3 Tools Inc. MIT License, see NOTICE.

//! Rows are never read from a browser's own database: SQLite's backup copies it
//! into one in memory, and that one is read. No cookie is written to the disk.
//! Beside a database with a log SQLite may put the `-shm` file the browser itself
//! has there: an index of the log, with page numbers and no cookie.

use std::path::Path;
use std::time::Duration;

use rusqlite::backup::{Backup, StepResult};
use rusqlite::{Connection, ErrorCode, OpenFlags, Row, ffi};

use crate::{ReadError, Secret, cookie};

/// Copies the database at `source` into memory and lets `read` have the copy,
/// which can't be written.
pub(crate) fn with_copy<T>(
    source: &Path,
    read: impl FnOnce(&Connection) -> rusqlite::Result<T>,
) -> Result<T, ReadError> {
    in_memory(source)
        .and_then(|copy| read(&copy))
        .map_err(|error| failure(&error))
}

/// What is still in the write-ahead log is part of the copy.
fn in_memory(source: &Path) -> rusqlite::Result<Connection> {
    let source = Connection::open_with_flags(
        source,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    source.busy_timeout(Duration::from_millis(500))?;
    let mut copy = Connection::open_in_memory()?;
    // What SQLite sets aside while it works stays in memory too.
    copy.execute_batch("pragma temp_store = memory")?;
    loop {
        // All pages in one step, so from one state of the database.
        let step = Backup::new(&source, &mut copy)?.step(-1)?;
        match step {
            StepResult::Done => break,
            StepResult::More => {}
            _ => {
                let busy = ffi::Error::new(ffi::SQLITE_BUSY);
                return Err(rusqlite::Error::SqliteFailure(busy, None));
            }
        }
    }
    copy.execute_batch("pragma query_only = on")?;
    Ok(copy)
}

/// A name or a value from a row, `None` when it isn't text: one such cookie
/// must not keep the others from being read.
pub(crate) fn secret(row: &Row<'_>, column: usize) -> rusqlite::Result<Option<Secret>> {
    Ok(row.get_ref(column)?.as_bytes().ok().and_then(cookie::text))
}

/// Only the kind: SQLite's own text could quote what it read.
fn failure(error: &rusqlite::Error) -> ReadError {
    match error.sqlite_error_code() {
        Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => ReadError::InUse,
        // It would have to write beside the database to finish what the browser
        // left there. That is the browser's to do.
        Some(ErrorCode::CannotOpen | ErrorCode::ReadOnly | ErrorCode::SystemIoFailure) => {
            ReadError::LeftUnfinished
        }
        _ => ReadError::Unreadable,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A made-up database with two rows that are still in its log.
    fn database(folder: &Path) -> (std::path::PathBuf, Connection) {
        let path = folder.join("made-up.sqlite");
        let writer = Connection::open(&path).unwrap();
        writer
            .execute_batch(
                "pragma journal_mode = wal; pragma wal_autocheckpoint = 0; \
                 create table t (v); insert into t values (1), (2);",
            )
            .unwrap();
        (path, writer)
    }

    fn files(folder: &Path) -> Vec<std::ffi::OsString> {
        let mut names: Vec<_> = std::fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        names.sort();
        names
    }

    fn count(copy: &Connection) -> rusqlite::Result<i64> {
        copy.query_row("select count(*) from t", [], |row| row.get(0))
    }

    #[test]
    fn the_copy_has_what_is_still_in_the_log_and_never_touches_the_disk() {
        let folder = tempfile::tempdir().unwrap();
        let (source, _writer) = database(folder.path());
        let before = files(folder.path());
        let rows = with_copy(&source, |copy| {
            assert_eq!(files(folder.path()), before);
            assert_eq!(copy.path(), Some(""), "in memory");
            count(copy)
        });
        assert_eq!(rows, Ok(2));
        assert_eq!(files(folder.path()), before);
    }

    /// Not as root, who may write anywhere.
    #[cfg(unix)]
    #[test]
    fn what_only_the_browser_can_finish_is_left_to_it() {
        use std::os::unix::fs::PermissionsExt;
        let folder = tempfile::tempdir().unwrap();
        let (source, _writer) = database(folder.path());
        let closed = folder.path().join("closed");
        std::fs::create_dir(&closed).unwrap();
        let copy = closed.join("made-up.sqlite");
        std::fs::copy(&source, &copy).unwrap();
        std::fs::copy(
            source.with_extension("sqlite-wal"),
            copy.with_extension("sqlite-wal"),
        )
        .unwrap();
        let before = files(&closed);
        let access = |mode| std::fs::set_permissions(&closed, PermissionsExt::from_mode(mode));
        access(0o500).unwrap();
        let refused = with_copy(&copy, count);
        access(0o700).unwrap();
        assert_eq!(refused, Err(ReadError::LeftUnfinished));
        assert_eq!(files(&closed), before);
    }

    #[test]
    fn the_copy_cannot_be_written_and_errors_name_only_their_kind() {
        let folder = tempfile::tempdir().unwrap();
        let (source, writer) = database(folder.path());
        let written = with_copy(&source, |copy| copy.execute("insert into t values (3)", []));
        assert!(written.is_err());
        assert_eq!(count(&writer), Ok(2));
        let missing = with_copy(&source, |copy| {
            copy.query_row("select v from missing", [], |row| row.get::<_, i64>(0))
        });
        assert_eq!(missing, Err(ReadError::Unreadable));
    }
}
