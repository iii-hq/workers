//! The steps in a session's database.

use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, OpenFlags, OptionalExtension, params};

/// The step types of `agy`'s `CORTEX_STEP_TYPE_*`.
const ERROR: i64 = 17;
/// The error comes first in its step, a stack trace after it.
const ERROR_BYTES: i64 = 16 * 1024;
/// How long a read waits for `agy`'s own write.
const BUSY: Duration = Duration::from_millis(100);

/// The error a prompt ended with: that of the last step after the one at
/// `after`, among other bytes.
pub(super) fn last_error(file: &Path, after: i64) -> rusqlite::Result<Option<String>> {
    let steps = open(file)?;
    let last: Option<(i64, Option<Vec<u8>>)> = steps
        .query_row(
            "SELECT step_type, substr(step_payload, 1, ?2) FROM steps \
             WHERE idx > ?1 ORDER BY idx DESC LIMIT 1",
            params![after, ERROR_BYTES],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let error = last.filter(|(kind, _)| *kind == ERROR);
    Ok(error.map(|(_, text)| String::from_utf8_lossy(&text.unwrap_or_default()).into_owned()))
}

/// The index of the last step, -1 for none.
pub(super) fn last_index(file: &Path) -> rusqlite::Result<i64> {
    let steps = open(file)?;
    // A session with no prompt yet may have no table either.
    let table = "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'steps'";
    let tables: i64 = steps.query_row(table, [], |row| row.get(0))?;
    if tables == 0 {
        return Ok(-1);
    }
    let last = "SELECT max(idx) FROM steps";
    let last: Option<i64> = steps.query_row(last, [], |row| row.get(0))?;
    Ok(last.unwrap_or(-1))
}

fn open(file: &Path) -> rusqlite::Result<Connection> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY
        | OpenFlags::SQLITE_OPEN_NO_MUTEX
        | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    let steps = Connection::open_with_flags(file, flags)?;
    steps.busy_timeout(BUSY)?;
    Ok(steps)
}
