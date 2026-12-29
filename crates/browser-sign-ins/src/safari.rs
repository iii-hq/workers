// Ported from T3 Code. Copyright (c) 2026 T3 Tools Inc. MIT License, see NOTICE.

//! The cookies of Safari, in a file format of its own (`binarycookies`). The
//! file is read in one go, so no copy of it is put anywhere.
//!
//! Every length and offset is checked: a damaged file must not make up cookies.

use std::collections::BTreeMap;
use std::path::Path;

use zeroize::Zeroizing;

use crate::ReadError;
use crate::cookie::{Cookie, LeftOut, SameSite, Seen, SiteCookies, bare_host, text};
use crate::sources::Blocked;

/// Safari counts seconds from 2001.
const EPOCH_OFFSET_SECONDS: i64 = 978_307_200;
const PAGE_HEADER: usize = 12;
const RECORD_HEADER: usize = 56;
const SECURE: u32 = 0x1;
const HTTP_ONLY: u32 = 0x4;

/// macOS answers "operation not permitted" without Full Disk Access; "permission
/// denied" is something else, which that access wouldn't change.
fn is_missing_access(error: &std::io::Error) -> bool {
    const EPERM: i32 = 1;
    error.raw_os_error() == Some(EPERM)
}

/// Only opening tells: the file is listed without the access too.
pub(crate) fn access_denied(file: &Path) -> bool {
    std::fs::File::open(file).is_err_and(|error| is_missing_access(&error))
}

pub(crate) fn load(file: &Path) -> Result<Zeroizing<Vec<u8>>, ReadError> {
    std::fs::read(file).map(Zeroizing::new).map_err(|error| {
        if is_missing_access(&error) {
            ReadError::Blocked(Blocked::NeedsFullDiskAccess)
        } else {
            ReadError::Unreadable
        }
    })
}

/// Every cookie's host and whether it stays behind. Reads no name or value.
pub(crate) fn seen(file: &[u8], now: i64) -> Result<Vec<Seen>, ReadError> {
    let records = records(file).ok_or(ReadError::Unreadable)?;
    Ok(records
        .iter()
        .map(|record| Seen {
            host: record.host(),
            left_out: record
                .expires()
                .is_some_and(|at| at <= now)
                .then_some(LeftOut::Expired),
        })
        .collect())
}

/// The cookies of `hosts` that may be copied.
pub(crate) fn read_into(
    sites: &mut BTreeMap<String, SiteCookies>,
    file: &[u8],
    hosts: &[String],
    now: i64,
) -> Result<(), ReadError> {
    for record in records(file).ok_or(ReadError::Unreadable)? {
        let host = record.host();
        let expires = record.expires();
        if !hosts.contains(&host) || expires.is_some_and(|at| at <= now) {
            continue;
        }
        let site = SiteCookies::of(sites, &host);
        let path = std::str::from_utf8(record.path).ok();
        let (Some(name), Some(value), Some(path)) = (text(record.name), text(record.value), path)
        else {
            site.leave_out(LeftOut::Damaged);
            continue;
        };
        site.cookies.push(Cookie {
            host: bare_host(&host).to_string(),
            host_only: !host.starts_with('.'),
            name,
            value,
            path: if path.is_empty() { "/" } else { path }.to_string(),
            secure: record.flags & SECURE != 0,
            http_only: record.flags & HTTP_ONLY != 0,
            expires,
            // How Safari notes it isn't documented. Guessing `None` would send
            // the cookie along with more requests.
            same_site: SameSite::Lax,
        });
    }
    Ok(())
}

/// A cookie as it lies in the file. No `Debug`.
struct Record<'a> {
    host: &'a [u8],
    name: &'a [u8],
    path: &'a [u8],
    value: &'a [u8],
    flags: u32,
    expiry: f64,
}

impl Record<'_> {
    fn host(&self) -> String {
        String::from_utf8_lossy(self.host).into_owned()
    }

    fn expires(&self) -> Option<i64> {
        // `as` keeps an absurd number at the end of the range.
        (self.expiry > 0.0)
            .then(|| (self.expiry.floor() as i64).saturating_add(EPOCH_OFFSET_SECONDS))
    }
}

/// All records, or `None` when anything about the file is off.
fn records(file: &[u8]) -> Option<Vec<Record<'_>>> {
    if file.get(..4)? != b"cook" {
        return None;
    }
    let pages = big(file, 4)?;
    let mut start = pages.checked_mul(4)?.checked_add(8)?;
    let sizes = file.get(8..start)?;
    let mut records = Vec::new();
    for size in sizes.chunks_exact(4) {
        let end = start.checked_add(big(size, 0)?)?;
        page(file.get(start..end)?, &mut records)?;
        start = end;
    }
    // Then come eight bytes of checksum, and maybe a list with its length.
    let rest = file.get(start..)?;
    let whole = match rest.len() {
        0 | 8 => true,
        length if length >= 12 => big(rest, 8)?.checked_add(12)? == length,
        _ => false,
    };
    whole.then_some(records)
}

/// Inside a page, numbers are little-endian.
fn page<'a>(page: &'a [u8], records: &mut Vec<Record<'a>>) -> Option<()> {
    let count = little(page, 4)?;
    let table_end = count.checked_mul(4)?.checked_add(PAGE_HEADER)?;
    if table_end > page.len() {
        return None;
    }
    let mut ranges = Vec::new();
    for index in 0..count {
        let start = little(page, 8 + index * 4)?;
        let size = little(page, start)?;
        let end = start.checked_add(size)?;
        if start < table_end || size < RECORD_HEADER || end > page.len() {
            return None;
        }
        ranges.push(start..end);
    }
    // In any order, but none over another.
    let mut sorted = ranges.clone();
    sorted.sort_by_key(|range| range.start);
    if sorted.windows(2).any(|pair| pair[1].start < pair[0].end) {
        return None;
    }
    for range in ranges {
        let record = record(page.get(range)?)?;
        if !record.host.is_empty() && !record.name.is_empty() {
            records.push(record);
        }
    }
    Some(())
}

fn record(record: &[u8]) -> Option<Record<'_>> {
    let part = |at: usize| {
        let start = little(record, at)?;
        let rest = record.get(start..).filter(|_| start >= RECORD_HEADER)?;
        if rest.is_empty() {
            return None;
        }
        Some(rest.split(|&byte| byte == 0).next().unwrap_or(rest))
    };
    Some(Record {
        flags: u32::from_le_bytes(four(record, 8)?),
        host: part(16)?,
        name: part(20)?,
        path: part(24)?,
        value: part(28)?,
        expiry: f64::from_le_bytes(record.get(40..48)?.try_into().ok()?),
    })
}

fn four(bytes: &[u8], at: usize) -> Option<[u8; 4]> {
    bytes.get(at..at.checked_add(4)?)?.try_into().ok()
}

fn big(bytes: &[u8], at: usize) -> Option<usize> {
    usize::try_from(u32::from_be_bytes(four(bytes, at)?)).ok()
}

fn little(bytes: &[u8], at: usize) -> Option<usize> {
    usize::try_from(u32::from_le_bytes(four(bytes, at)?)).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_missing_access_is_one_the_person_can_give() {
        assert!(is_missing_access(&std::io::Error::from_raw_os_error(1)));
        assert!(!is_missing_access(&std::io::Error::from_raw_os_error(13)));
        assert!(!is_missing_access(&std::io::Error::from_raw_os_error(2)));
    }
}
