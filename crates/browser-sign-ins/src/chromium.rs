// Ported from T3 Code. Copyright (c) 2026 T3 Tools Inc. MIT License, see NOTICE.

//! The cookies of Chrome and its relatives.

use std::collections::BTreeMap;

use aes::Aes128;
use cbc::cipher::block_padding::Pkcs7;
use cbc::cipher::{BlockDecryptMut, KeyIvInit};
use rusqlite::Connection;
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::cookie::{Cookie, LeftOut, SameSite, Seen, SiteCookies, bare_host, text};
use crate::database::secret;
use crate::host::Os;
use crate::keys::{Key, KeyError, KeyRequest, KeyStore};
use crate::{ReadError, Secret};

/// Chromium uses the same start value, 16 spaces, for every cookie.
const START: [u8; 16] = [b' '; 16];
/// What Linux builds use when there is no keyring.
const WITHOUT_KEYRING: &str = "peanuts";
/// Chromium counts microseconds from 1601.
const EPOCH_OFFSET_SECONDS: i64 = 11_644_473_600;
const MICROS: i64 = 1_000_000;

/// A cookie as stored. No `Debug`: the old plain column is a value too.
pub(crate) struct Row {
    host: String,
    name: Option<Secret>,
    plain: Option<Secret>,
    encrypted: Zeroizing<Vec<u8>>,
    path: String,
    expires: Option<i64>,
    secure: bool,
    http_only: bool,
    same_site: i64,
}

pub(crate) struct Rows {
    version: i64,
    rows: Vec<Row>,
}

/// The version of the tables. `None` without cookies: Chromium replaces a
/// damaged file by an empty one and fills it at its next write.
fn version(database: &Connection) -> rusqlite::Result<Option<i64>> {
    let tables: i64 = database.query_row(
        "select count(*) from sqlite_master where type = 'table' and name = 'cookies'",
        [],
        |row| row.get(0),
    )?;
    if tables == 0 {
        return Ok(None);
    }
    database
        .query_row(
            "select cast(value as integer) from meta where key = 'version'",
            [],
            |row| row.get(0),
        )
        .map(Some)
}

/// Partitioned cookies came with version 15.
fn partition_column(version: i64) -> &'static str {
    if version >= 15 {
        "top_frame_site_key"
    } else {
        "''"
    }
}

/// Every cookie's host and whether it stays behind. Reads no name or value.
pub(crate) fn seen(database: &Connection, now: i64) -> rusqlite::Result<Vec<Seen>> {
    let Some(version) = version(database)? else {
        return Ok(Vec::new());
    };
    let partition = partition_column(version);
    database
        .prepare(&format!(
            "select host_key, {partition} <> '', expires_utc from cookies"
        ))?
        .query_map([], |row| {
            let expires = unix_seconds(row.get(2)?);
            Ok(Seen {
                host: row.get(0)?,
                left_out: if row.get(1)? {
                    Some(LeftOut::Partitioned)
                } else {
                    expires
                        .is_some_and(|at| at <= now)
                        .then_some(LeftOut::Expired)
                },
            })
        })?
        .collect()
}

/// The cookies of `hosts` that may be copied, still encrypted.
pub(crate) fn rows(database: &Connection, hosts: &[String], now: i64) -> rusqlite::Result<Rows> {
    let Some(version) = version(database)? else {
        return Ok(Rows {
            version: 0,
            rows: Vec::new(),
        });
    };
    let partition = partition_column(version);
    let mut statement = database.prepare(&format!(
        "select host_key, name, value, cast(encrypted_value as blob), path, expires_utc, is_secure, \
         is_httponly, samesite from cookies where host_key = ?1 and {partition} = ''"
    ))?;
    let mut rows = Vec::new();
    for host in hosts {
        let found = statement.query_map([host], |row| {
            Ok(Row {
                host: row.get(0)?,
                name: secret(row, 1)?,
                plain: secret(row, 2)?,
                encrypted: Zeroizing::new(row.get(3)?),
                path: row.get(4)?,
                expires: unix_seconds(row.get(5)?),
                secure: row.get(6)?,
                http_only: row.get(7)?,
                same_site: row.get(8)?,
            })
        })?;
        for row in found {
            let row = row?;
            if row.expires.is_none_or(|at| at > now) {
                rows.push(row);
            }
        }
    }
    Ok(Rows { version, rows })
}

/// Zero stands for: until the browser is closed.
fn unix_seconds(micros: i64) -> Option<i64> {
    (micros > 0).then(|| micros / MICROS - EPOCH_OFFSET_SECONDS)
}

#[derive(Default)]
struct Keys {
    v10: Option<Key>,
    v11: Option<Key>,
    /// Some Linux builds used an empty passphrase (crbug.com/1195256).
    empty: Option<Key>,
    /// Why there is no `v11`.
    missing: Option<KeyError>,
}

/// Asks for a passphrase only when one of the rows needs it.
fn keys(rows: &[Row], store: &dyn KeyStore, request: &KeyRequest) -> Result<Keys, KeyError> {
    let any = |prefix: &[u8]| rows.iter().any(|row| row.encrypted.starts_with(prefix));
    let derive = |passphrase: &str| Some(Key::derive(passphrase, request.os));
    let mut keys = Keys::default();
    if request.os == Os::MacOs {
        if any(b"v10") {
            keys.v10 = derive(store.passphrase(request)?.expose());
        }
        return Ok(keys);
    }
    keys.v10 = derive(WITHOUT_KEYRING);
    keys.empty = derive("");
    if any(b"v11") {
        match store.passphrase(request) {
            Ok(passphrase) => keys.v11 = derive(passphrase.expose()),
            // A no is a no, also for the cookies that need no key.
            Err(KeyError::Refused) => return Err(KeyError::Refused),
            Err(error) => keys.missing = Some(error),
        }
    }
    Ok(keys)
}

/// Decrypts the rows into the sites they belong to.
pub(crate) fn decrypt_into(
    sites: &mut BTreeMap<String, SiteCookies>,
    found: Rows,
    store: &dyn KeyStore,
    request: &KeyRequest,
) -> Result<(), ReadError> {
    let keys = keys(&found.rows, store, request).map_err(ReadError::Key)?;
    let mut readable = 0;
    for row in found.rows {
        let site = SiteCookies::of(sites, &row.host);
        let value = if row.encrypted.is_empty() {
            row.plain.ok_or(LeftOut::Damaged)
        } else {
            decrypt(&row.encrypted, &keys, &row.host, found.version)
        };
        match value.and_then(|value| Ok((row.name.ok_or(LeftOut::Damaged)?, value))) {
            Ok((name, value)) => {
                readable += 1;
                site.cookies.push(Cookie {
                    host: bare_host(&row.host).to_string(),
                    host_only: !row.host.starts_with('.'),
                    name,
                    value,
                    path: row.path,
                    secure: row.secure,
                    http_only: row.http_only,
                    expires: row.expires,
                    same_site: same_site(row.same_site),
                });
            }
            Err(why) => site.leave_out(why),
        }
    }
    match keys.missing {
        Some(error) if readable == 0 => Err(ReadError::Key(error)),
        _ => Ok(()),
    }
}

fn same_site(column: i64) -> SameSite {
    match column {
        0 => SameSite::None,
        1 => SameSite::Lax,
        2 => SameSite::Strict,
        _ => SameSite::Unspecified,
    }
}

/// The first three bytes say how the rest is locked.
fn decrypt(encrypted: &[u8], keys: &Keys, host: &str, version: i64) -> Result<Secret, LeftOut> {
    let (key, rest) = match encrypted.split_at_checked(3) {
        Some((b"v10", rest)) => (&keys.v10, rest),
        Some((b"v11", rest)) => (&keys.v11, rest),
        // Another lock, such as `v20`, which only the browser itself opens, or
        // the `v12` of a sandboxed Linux build.
        Some(([b'v', b'0'..=b'9', b'0'..=b'9'], _)) => return Err(LeftOut::Locked),
        // From before cookies were locked.
        _ => {
            return own_value(encrypted, host, version)
                .and_then(text)
                .ok_or(LeftOut::Damaged);
        }
    };
    for key in [key, &keys.empty].into_iter().flatten() {
        let mut buffer = Zeroizing::new(rest.to_vec());
        let opened = cbc::Decryptor::<Aes128>::new(key.bytes().into(), &START.into())
            .decrypt_padded_mut::<Pkcs7>(&mut buffer);
        // A wrong key gives nonsense: now and then with a valid ending, but not
        // with this host's hash, or as text.
        if let Ok(value) = opened
            && let Some(value) = own_value(value, host, version).and_then(text)
        {
            return Ok(value);
        }
    }
    Err(LeftOut::Locked)
}

/// From version 24 on, the host's hash stands before the value. A value with
/// another host's hash was moved there, and isn't this host's.
fn own_value<'a>(value: &'a [u8], host: &str, version: i64) -> Option<&'a [u8]> {
    if version < 24 {
        return Some(value);
    }
    value.strip_prefix(Sha256::digest(host.as_bytes()).as_slice())
}
