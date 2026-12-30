//! The steps in a session's database.

use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, OpenFlags, OptionalExtension, params};

/// The step types of `agy`'s `CORTEX_STEP_TYPE_*`.
const USER: i64 = 14;
const PLANNER: i64 = 15;
const ERROR: i64 = 17;
/// Of its `CORTEX_STEP_STATUS_*`. Any other counts as at work: it may be a
/// step that waits.
const DONE: i64 = 3;
/// What stands in the step of a command that runs on in the background, which
/// stays like that when the command ends.
const BACKGROUND: &[u8] = b"running as a background task with task id";
/// The fields of a planner's step (protobuf): the response, and in it the
/// text and the tool calls.
const RESPONSE: u64 = 20;
const TEXT: u64 = 1;
const CALLS: u64 = 7;
/// A longer reply is not looked into.
const REPLY_BYTES: i64 = 1024 * 1024;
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

/// True when the last step is the model's whole answer to the prompt sent
/// after the step at `after`: done, with a text and no tool call, after the
/// person's messages. False with anything at work after the step at `since`, or
/// that ever ran in the background there, and an error for a database that
/// doesn't say all of that. One statement, so nothing changes between its
/// parts.
pub(super) fn finished(
    file: &Path,
    after: i64,
    since: i64,
    prompts: i64,
) -> rusqlite::Result<bool> {
    let steps = open(file)?;
    let reply: Option<Vec<u8>> = steps
        .query_row(
            "SELECT step_payload FROM steps AS reply \
             WHERE idx = (SELECT max(idx) FROM steps) AND idx > ?1 \
             AND step_type = ?2 AND status = ?3 AND step_format = 0 \
             AND length(step_payload) <= ?4 \
             AND ?8 <= (SELECT count(*) FROM steps AS asked WHERE asked.step_type = ?5 \
                 AND asked.idx > ?1 AND asked.idx < reply.idx) \
             AND NOT EXISTS (SELECT 1 FROM steps AS other \
                 WHERE other.idx > ?6 \
                 AND (other.status IS NOT ?3 OR instr(other.step_payload, ?7) > 0))",
            params![
                after,
                PLANNER,
                DONE,
                REPLY_BYTES,
                USER,
                since,
                BACKGROUND,
                prompts
            ],
            |row| row.get(0),
        )
        .optional()?;
    Ok(reply.is_some_and(|reply| answers(&reply) == Some(true)))
}

/// Whether a planner's step has a text and calls no tool; none when it can't
/// be read.
fn answers(step: &[u8]) -> Option<bool> {
    let response = fields(step)?.into_iter().find(|(n, _)| *n == RESPONSE)?.1;
    let parts = fields(response)?;
    let calls = parts.iter().any(|(n, _)| *n == CALLS);
    let text = parts.iter().find(|(n, _)| *n == TEXT);
    let says = text.is_some_and(|(_, text)| !text.trim_ascii().is_empty());
    Some(says && !calls)
}

/// The fields of a protobuf message that hold bytes, the others left out;
/// none when it isn't one.
fn fields(mut bytes: &[u8]) -> Option<Vec<(u64, &[u8])>> {
    let mut out = Vec::new();
    while !bytes.is_empty() {
        let key = varint(&mut bytes)?;
        let length = match key & 7 {
            0 => {
                varint(&mut bytes)?;
                continue;
            }
            1 => 8,
            2 => usize::try_from(varint(&mut bytes)?).ok()?,
            5 => 4,
            _ => return None,
        };
        let (value, rest) = bytes.split_at_checked(length)?;
        if key & 7 == 2 {
            out.push((key >> 3, value));
        }
        bytes = rest;
    }
    Some(out)
}

fn varint(bytes: &mut &[u8]) -> Option<u64> {
    let mut value = 0;
    for shift in (0..64).step_by(7) {
        let (byte, rest) = bytes.split_first()?;
        *bytes = rest;
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Some(value);
        }
    }
    None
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A field of bytes, up to 127 of them.
    fn field(number: u8, value: &[u8]) -> Vec<u8> {
        let key = (u16::from(number) << 3) | 2;
        let mut out = vec![(key & 0x7f) as u8];
        if key > 0x7f {
            out[0] |= 0x80;
            out.push((key >> 7) as u8);
        }
        out.push(value.len() as u8);
        out.extend(value);
        out
    }

    #[test]
    fn only_a_text_without_a_tool_call_is_an_answer() {
        let (text, blank) = (field(1, b"All done."), field(1, b" \n"));
        let (thought, call) = (field(3, b"Let me think."), field(7, b"\x0a\x01a"));
        // A number before the response, as other fields are.
        let step = |parts: &[&[u8]]| {
            let mut whole = vec![0x08, 0x96, 0x01];
            whole.extend(field(20, &parts.concat()));
            whole
        };
        assert_eq!(answers(&step(&[&text])), Some(true));
        assert_eq!(answers(&step(&[&thought, &text])), Some(true));
        assert_eq!(answers(&step(&[&text, &call])), Some(false));
        assert_eq!(answers(&step(&[&blank, &thought])), Some(false));
        assert_eq!(answers(&step(&[&thought])), Some(false));
        // Cut off, without a response, and no protobuf at all.
        let whole = step(&[&text]);
        assert_eq!(answers(&whole[..whole.len() - 1]), None);
        assert_eq!(answers(&text), None);
        assert_eq!(answers(b"All done."), None);
        assert_eq!(answers(&[0xff; 12]), None);
    }
}
