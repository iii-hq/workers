//! Made-up computers in temporary folders. Nothing here looks at the home
//! folder, the keychain or the keyring of whoever runs the tests.
#![allow(dead_code)]

use std::cell::Cell;
use std::path::{Path, PathBuf};

use aes::Aes128;
use cbc::cipher::block_padding::Pkcs7;
use cbc::cipher::{BlockEncryptMut, KeyIvInit};
use iii_browser_sign_ins::{Host, KeyError, KeyRequest, KeyStore, Os, Secret};
use rusqlite::Connection;
use sha2::{Digest, Sha256};

/// The year 2100, in Unix seconds.
pub const LATER: i64 = 4_102_444_800;
pub const LONG_AGO: i64 = 1_000_000_000;

pub struct Computer {
    folder: tempfile::TempDir,
    pub host: Host,
}

impl Computer {
    pub fn new(os: Os) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let home = folder.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        Self {
            host: Host::at(os, &home),
            folder,
        }
    }

    pub fn path(&self, below_home: &str) -> PathBuf {
        self.host.home.join(below_home)
    }

    pub fn write(&self, below_home: &str, contents: impl AsRef<[u8]>) -> PathBuf {
        let path = self.path(below_home);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, contents).unwrap();
        path
    }

    /// Every file below the home folder.
    pub fn files(&self) -> Vec<PathBuf> {
        let mut files = Vec::new();
        let mut folders = vec![self.host.home.clone()];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    folders.push(path);
                } else {
                    files.push(path);
                }
            }
        }
        files.sort();
        files
    }
}

/// Answers with a fixed result and counts how often it was asked.
pub struct Keys {
    answer: Result<&'static str, KeyError>,
    pub asked: Cell<usize>,
}

impl Keys {
    pub fn with(answer: Result<&'static str, KeyError>) -> Self {
        Self {
            answer,
            asked: Cell::new(0),
        }
    }

    /// For a browser that needs none.
    pub fn none() -> Self {
        Self::with(Err(KeyError::Unavailable))
    }
}

impl KeyStore for Keys {
    fn passphrase(&self, _: &KeyRequest) -> Result<Secret, KeyError> {
        self.asked.set(self.asked.get() + 1);
        self.answer.map(|text| Secret::new(text.to_string()))
    }
}

pub struct ChromiumCookie<'a> {
    pub host: &'a str,
    pub name: &'a str,
    pub plain: &'a str,
    pub encrypted: Vec<u8>,
    pub expires: i64,
    pub partition: &'a str,
    pub same_site: i64,
}

impl<'a> ChromiumCookie<'a> {
    pub fn new(host: &'a str, name: &'a str, encrypted: Vec<u8>) -> Self {
        Self {
            host,
            name,
            plain: "",
            encrypted,
            expires: LATER,
            partition: "",
            same_site: 1,
        }
    }
}

pub fn chromium_database(path: &Path, version: i64, cookies: &[ChromiumCookie<'_>]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let database = Connection::open(path).unwrap();
    // Before version 15 there was no such column.
    let partition = if version >= 15 {
        "top_frame_site_key"
    } else {
        "something_else"
    };
    database
        .execute_batch(&format!(
            "create table meta (key longvarchar primary key, value longvarchar);
             insert into meta values ('version', '{version}');
             create table cookies (host_key text, {partition} text, name text, value text,
               encrypted_value blob, path text, expires_utc integer, is_secure integer,
               is_httponly integer, samesite integer);"
        ))
        .unwrap();
    for cookie in cookies {
        let expires = if cookie.expires == 0 {
            0
        } else {
            (cookie.expires + 11_644_473_600) * 1_000_000
        };
        database
            .execute(
                "insert into cookies values (?1, ?2, ?3, ?4, ?5, '/', ?6, 1, 1, ?7)",
                rusqlite::params![
                    cookie.host,
                    cookie.partition,
                    cookie.name,
                    cookie.plain,
                    cookie.encrypted,
                    expires,
                    cookie.same_site
                ],
            )
            .unwrap();
    }
}

/// Locks a value the way Chromium does, written out apart from the crate's own
/// code. `rounds` is 1003 on macOS and 1 on Linux.
pub fn lock(prefix: &str, passphrase: &str, rounds: u32, value: &[u8]) -> Vec<u8> {
    let mut key = [0u8; 16];
    pbkdf2::pbkdf2_hmac::<sha1::Sha1>(passphrase.as_bytes(), b"saltysalt", rounds, &mut key);
    let mut buffer = value.to_vec();
    buffer.resize(value.len() + 16, 0);
    let locked = cbc::Encryptor::<Aes128>::new(&key.into(), &[b' '; 16].into())
        .encrypt_padded_mut::<Pkcs7>(&mut buffer, value.len())
        .unwrap();
    [prefix.as_bytes(), locked].concat()
}

/// A value as Chromium 127 and later binds it to its host.
pub fn bound(host: &str, value: &str) -> Vec<u8> {
    [Sha256::digest(host.as_bytes()).as_slice(), value.as_bytes()].concat()
}

pub struct FirefoxCookie<'a> {
    pub host: &'a str,
    pub name: &'a str,
    pub value: &'a str,
    pub attributes: &'a str,
    pub expiry: i64,
    pub same_site: Option<i64>,
    pub raw_same_site: Option<i64>,
}

impl<'a> FirefoxCookie<'a> {
    pub fn new(host: &'a str, name: &'a str, value: &'a str) -> Self {
        Self {
            host,
            name,
            value,
            attributes: "",
            expiry: LATER * 1000,
            same_site: Some(1),
            raw_same_site: Some(1),
        }
    }
}

pub fn firefox_database(path: &Path, version: i64, cookies: &[FirefoxCookie<'_>]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let database = Connection::open(path).unwrap();
    database
        .execute_batch(&format!(
            "pragma user_version = {version};
             create table moz_cookies (originAttributes text not null default '', name text,
               value text, host text, path text, expiry integer, isSecure integer,
               isHttpOnly integer, sameSite integer, rawSameSite integer);"
        ))
        .unwrap();
    for cookie in cookies {
        database
            .execute(
                "insert into moz_cookies values (?1, ?2, ?3, ?4, '/', ?5, 1, 0, ?6, ?7)",
                rusqlite::params![
                    cookie.attributes,
                    cookie.name,
                    cookie.value,
                    cookie.host,
                    cookie.expiry,
                    cookie.same_site,
                    cookie.raw_same_site
                ],
            )
            .unwrap();
    }
}

pub struct SafariCookie<'a> {
    pub host: &'a str,
    pub name: &'a str,
    pub value: &'a str,
    pub flags: u32,
    /// Seconds since 2001; zero ends with the browser.
    pub expiry: f64,
}

pub fn safari_record(cookie: &SafariCookie<'_>) -> Vec<u8> {
    let texts = [cookie.host, cookie.name, "/", cookie.value];
    let mut offsets = Vec::new();
    let mut end = 56u32;
    for text in texts {
        offsets.push(end);
        end += u32::try_from(text.len()).unwrap() + 1;
    }
    let mut record = Vec::new();
    for number in [end, 0, cookie.flags, 0] {
        record.extend(number.to_le_bytes());
    }
    for offset in offsets {
        record.extend(offset.to_le_bytes());
    }
    record.extend([0; 8]);
    record.extend(cookie.expiry.to_le_bytes());
    record.extend([0; 8]);
    for text in texts {
        record.extend(text.as_bytes());
        record.push(0);
    }
    record
}

/// One page with these records; `offsets` replaces where the table points.
pub fn safari_page(records: &[Vec<u8>], offsets: Option<&[u32]>) -> Vec<u8> {
    let count = u32::try_from(records.len()).unwrap();
    let mut page = 0x100u32.to_be_bytes().to_vec();
    page.extend(count.to_le_bytes());
    let mut start = 12 + count * 4;
    let mut own = Vec::new();
    for record in records {
        own.push(start);
        start += u32::try_from(record.len()).unwrap();
    }
    for offset in offsets.unwrap_or(&own) {
        page.extend(offset.to_le_bytes());
    }
    page.extend([0; 4]);
    page.extend(records.concat());
    page
}

pub fn safari_file(pages: &[Vec<u8>]) -> Vec<u8> {
    let mut file = b"cook".to_vec();
    file.extend(u32::try_from(pages.len()).unwrap().to_be_bytes());
    for page in pages {
        file.extend(u32::try_from(page.len()).unwrap().to_be_bytes());
    }
    file.extend(pages.concat());
    file
}
