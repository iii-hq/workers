// Ported from T3 Code. Copyright (c) 2026 T3 Tools Inc. MIT License, see NOTICE.

//! The cookies of Firefox and Zen, which keep them unencrypted.

use std::collections::BTreeMap;

use rusqlite::Connection;

use crate::cookie::{Cookie, LeftOut, SameSite, Seen, SiteCookies, bare_host};
use crate::database::secret;

fn version(database: &Connection) -> rusqlite::Result<i64> {
    database.query_row("pragma user_version", [], |row| row.get(0))
}

/// From version 16 on, the end is in milliseconds. Zero or less stands for:
/// until the browser is closed.
fn unix_seconds(expiry: i64, version: i64) -> Option<i64> {
    (expiry > 0).then_some(if version >= 16 { expiry / 1000 } else { expiry })
}

/// What sets a cookie apart: nothing, another site's page around it, or a
/// container or a private window.
fn apart(attributes: &str) -> Option<LeftOut> {
    if attributes.is_empty() {
        None
    } else if attributes.contains("partitionKey=") {
        Some(LeftOut::Partitioned)
    } else {
        Some(LeftOut::Container)
    }
}

/// Every cookie's host and whether it stays behind. Reads no name or value.
pub(crate) fn seen(database: &Connection, now: i64) -> rusqlite::Result<Vec<Seen>> {
    let version = version(database)?;
    database
        .prepare("select host, originAttributes, expiry from moz_cookies")?
        .query_map([], |row| {
            let attributes: String = row.get(1)?;
            let expires = unix_seconds(row.get(2)?, version);
            let expired = expires.is_some_and(|at| at <= now);
            Ok(Seen {
                host: row.get(0)?,
                left_out: apart(&attributes).or(expired.then_some(LeftOut::Expired)),
            })
        })?
        .collect()
}

/// The cookies of `hosts` that may be copied.
pub(crate) fn read_into(
    sites: &mut BTreeMap<String, SiteCookies>,
    database: &Connection,
    hosts: &[String],
    now: i64,
) -> rusqlite::Result<()> {
    let version = version(database)?;
    // Versions 10 to 14 wrote "lax" for a cookie that said nothing, and kept
    // what it did say in a column of its own.
    let declared = if (10..=14).contains(&version) {
        "rawSameSite"
    } else {
        "null"
    };
    let mut statement = database.prepare(&format!(
        "select host, name, value, path, expiry, isSecure, isHttpOnly, sameSite, {declared} \
         from moz_cookies where host = ?1 and originAttributes = ''"
    ))?;
    for host in hosts {
        let mut found = statement.query([host])?;
        while let Some(row) = found.next()? {
            let expires = unix_seconds(row.get(4)?, version);
            if expires.is_some_and(|at| at <= now) {
                // Counted by `seen`.
                continue;
            }
            let host: String = row.get(0)?;
            let site = SiteCookies::of(sites, &host);
            let (Some(name), Some(value)) = (secret(row, 1)?, secret(row, 2)?) else {
                site.leave_out(LeftOut::Damaged);
                continue;
            };
            site.cookies.push(Cookie {
                host: bare_host(&host).to_string(),
                host_only: !host.starts_with('.'),
                name,
                value,
                path: row.get(3)?,
                expires,
                secure: row.get(5)?,
                http_only: row.get(6)?,
                same_site: same_site(row.get(7)?, row.get(8)?),
            });
        }
    }
    Ok(())
}

fn same_site(column: Option<i64>, declared: Option<i64>) -> SameSite {
    match (column, declared) {
        (Some(1), Some(0)) => SameSite::Unspecified,
        (Some(0), _) => SameSite::None,
        (Some(1), _) => SameSite::Lax,
        (Some(2), _) => SameSite::Strict,
        _ => SameSite::Unspecified,
    }
}
