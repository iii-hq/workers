//! On-disk layout of one persisted scope file (`<encoded scope>.bin`).
//!
//! Two layouts are read and written:
//!
//! - **Legacy:** an rkyv 0.8 archive of `KeyStorage(String)` with the default
//!   32-bit layout, holding the scope as JSON. It is the engine builtin kv's
//!   format, so it stays byte-identical for every scope it can hold. Its
//!   string length field has 30 usable bits, so it cannot hold a JSON longer
//!   than [`LEGACY_MAX_JSON_BYTES`].
//! - **Large (v1):** a 16-byte header ([`MAGIC`], version, reserved) followed
//!   by the same `KeyStorage(String)` archived with rkyv's 64-bit layout
//!   (`pointer_width_64`). Only scopes over the legacy limit use it, so older
//!   workers keep reading every file they could read before.
//!
//! rkyv selects its pointer width crate-wide, and this crate builds it with
//! 64-bit pointers. The legacy layout is therefore encoded and decoded here by
//! hand; `testdata/legacy_archive` holds archives produced by rkyv's 32-bit
//! layout that pin the codec to it byte for byte.

use std::io::{self, Read, Write};
use std::path::Path;

use anyhow::{Context, anyhow, bail, ensure};
use rkyv::{Archive, Deserialize as RkyvDeserialize, Serialize as RkyvSerialize};
use serde::de::DeserializeOwned;

/// Longest JSON the legacy layout can hold: rkyv's out-of-line string
/// capacity with a 32-bit length, `(1 << 30) - 1` bytes.
pub(crate) const LEGACY_MAX_JSON_BYTES: usize = (1 << 30) - 1;

/// First bytes of a large-format file. A legacy file starts with the scope's
/// JSON object (`{`), so the two layouts cannot be confused.
pub(crate) const MAGIC: [u8; 8] = *b"IIISTATE";

/// Version of the large-format body that follows the header.
const LARGE_FORMAT_VERSION: u32 = 1;

/// Magic, version and a reserved word. Keeps the rkyv body 16-byte aligned.
const HEADER_LEN: usize = 16;

/// Size of the archived string root in the legacy layout: a `u32` length and
/// an `i32` relative offset, or up to eight inline bytes.
const LEGACY_ROOT_LEN: usize = 8;

#[derive(Archive, RkyvSerialize, RkyvDeserialize)]
struct KeyStorage(String);

/// Writes `json` to `out` in the legacy layout when it fits, otherwise in the
/// large layout.
///
/// # Errors
///
/// Returns an error when writing to `out` fails or rkyv cannot archive the
/// JSON.
pub(crate) fn write_scope<W: Write>(out: &mut W, json: String) -> anyhow::Result<()> {
    write_scope_with_limit(out, json, LEGACY_MAX_JSON_BYTES)
}

fn write_scope_with_limit<W: Write>(
    out: &mut W,
    json: String,
    legacy_max: usize,
) -> anyhow::Result<()> {
    if json.len() <= legacy_max {
        return encode_legacy(out, json.as_bytes()).context("failed to write the legacy archive");
    }
    let len = json.len();
    out.write_all(&large_header())
        .context("failed to write the large-format header")?;
    let writer = rkyv::ser::writer::IoWriter::new(&mut *out);
    rkyv::api::high::to_bytes_in::<_, rkyv::rancor::Error>(&KeyStorage(json), writer).map_err(
        |error| anyhow!("rkyv could not archive the {len}-byte scope JSON (large format v{LARGE_FORMAT_VERSION}): {error}"),
    )?;
    Ok(())
}

fn large_header() -> [u8; HEADER_LEN] {
    let mut header = [0u8; HEADER_LEN];
    header[..8].copy_from_slice(&MAGIC);
    header[8..12].copy_from_slice(&LARGE_FORMAT_VERSION.to_le_bytes());
    header
}

/// Reads one scope file in either layout and decodes its JSON as `T`.
///
/// # Errors
///
/// Returns an error when the file cannot be read, its layout is invalid or of
/// an unknown version, or its JSON does not decode as `T`.
pub(crate) fn read_scope<T: DeserializeOwned>(path: &Path) -> anyhow::Result<T> {
    let mut file = std::fs::File::open(path).context("failed to open the scope file")?;
    let size = usize::try_from(file.metadata()?.len()).context("scope file too large")?;
    let mut head = [0u8; HEADER_LEN];
    let head_len = read_up_to(&mut file, &mut head)?;

    if head_len == HEADER_LEN && head[..8] == MAGIC {
        let version = u32::from_le_bytes([head[8], head[9], head[10], head[11]]);
        ensure!(
            version == LARGE_FORMAT_VERSION,
            "unsupported large-format version {version}; this worker reads v{LARGE_FORMAT_VERSION}"
        );
        let mut body = rkyv::util::AlignedVec::<16>::with_capacity(size - HEADER_LEN);
        body.extend_from_reader(&mut file)
            .context("failed to read the large-format body")?;
        let storage = rkyv::access::<ArchivedKeyStorage, rkyv::rancor::Error>(&body)
            .map_err(|error| anyhow!("invalid large-format archive: {error}"))?;
        return serde_json::from_str(storage.0.as_str()).context("failed to decode the scope JSON");
    }

    let mut bytes = Vec::with_capacity(size);
    bytes.extend_from_slice(&head[..head_len]);
    file.read_to_end(&mut bytes)
        .context("failed to read the scope file")?;
    let json = decode_legacy(&bytes)?;
    serde_json::from_str(json).context("failed to decode the scope JSON")
}

fn read_up_to(reader: &mut impl Read, buf: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        match reader.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(filled)
}

/// Encodes `json` exactly as rkyv 0.8's default (32-bit, little-endian)
/// layout archives `KeyStorage(json)`: the string root sits at the end of the
/// buffer, inline for up to eight bytes, otherwise after the 4-byte aligned
/// string bytes with a tagged length and an offset back to them.
pub(crate) fn encode_legacy<W: Write>(out: &mut W, json: &[u8]) -> io::Result<()> {
    if json.len() <= LEGACY_ROOT_LEN {
        let mut root = [0xff; LEGACY_ROOT_LEN];
        root[..json.len()].copy_from_slice(json);
        return out.write_all(&root);
    }
    if json.len() > LEGACY_MAX_JSON_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "{}-byte JSON exceeds the legacy format limit of {LEGACY_MAX_JSON_BYTES} bytes",
                json.len()
            ),
        ));
    }
    let padding = json.len().next_multiple_of(4) - json.len();
    let root_position = json.len() + padding;
    // Both fit: json.len() <= 2^30 - 1, so root_position <= 2^30 + 2.
    let len = json.len() as u32;
    let tagged_len = 0x80 | (len & 0x3f) | ((len >> 6) << 8);
    let offset = -(root_position as i32);
    out.write_all(json)?;
    out.write_all(&[0u8; 3][..padding])?;
    out.write_all(&tagged_len.to_le_bytes())?;
    out.write_all(&offset.to_le_bytes())
}

/// Decodes the JSON string of a legacy archive, with the bounds and UTF-8
/// checks rkyv's validation applies to it.
pub(crate) fn decode_legacy(bytes: &[u8]) -> anyhow::Result<&str> {
    let Some(root_position) = bytes.len().checked_sub(LEGACY_ROOT_LEN) else {
        bail!(
            "{}-byte file is shorter than a legacy archive root",
            bytes.len()
        );
    };
    ensure!(
        root_position % 4 == 0,
        "legacy archive root at byte {root_position} is not 4-byte aligned"
    );
    let root = &bytes[root_position..];
    let text = if root[0] & 0xc0 != 0x80 {
        let len = root
            .iter()
            .position(|byte| *byte == 0xff)
            .unwrap_or(LEGACY_ROOT_LEN);
        &root[..len]
    } else {
        let tagged_len = u32::from_le_bytes([root[0], root[1], root[2], root[3]]);
        let len = ((tagged_len & 0x3f) | ((tagged_len & !0xff) >> 2)) as usize;
        let offset = i32::from_le_bytes([root[4], root[5], root[6], root[7]]);
        let start = isize::try_from(root_position)
            .ok()
            .and_then(|position| position.checked_add(offset as isize))
            .and_then(|start| usize::try_from(start).ok());
        match start {
            Some(start)
                if start
                    .checked_add(len)
                    .is_some_and(|end| end <= root_position) =>
            {
                &bytes[start..start + len]
            }
            _ => bail!("legacy archive string ({len} bytes at offset {offset}) is out of bounds"),
        }
    };
    std::str::from_utf8(text).context("legacy archive string is not UTF-8")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Archives produced by rkyv 0.8.18's default 32-bit layout before this
    /// crate switched to 64-bit pointers: (JSON, archive bytes).
    const LEGACY_FIXTURES: [(&str, &[u8]); 9] = [
        (
            include_str!("testdata/legacy_archive/case-0.json"),
            include_bytes!("testdata/legacy_archive/case-0.bin"),
        ),
        (
            include_str!("testdata/legacy_archive/case-1.json"),
            include_bytes!("testdata/legacy_archive/case-1.bin"),
        ),
        (
            include_str!("testdata/legacy_archive/case-2.json"),
            include_bytes!("testdata/legacy_archive/case-2.bin"),
        ),
        (
            include_str!("testdata/legacy_archive/case-3.json"),
            include_bytes!("testdata/legacy_archive/case-3.bin"),
        ),
        (
            include_str!("testdata/legacy_archive/case-4.json"),
            include_bytes!("testdata/legacy_archive/case-4.bin"),
        ),
        (
            include_str!("testdata/legacy_archive/case-5.json"),
            include_bytes!("testdata/legacy_archive/case-5.bin"),
        ),
        (
            include_str!("testdata/legacy_archive/case-6.json"),
            include_bytes!("testdata/legacy_archive/case-6.bin"),
        ),
        (
            include_str!("testdata/legacy_archive/case-7.json"),
            include_bytes!("testdata/legacy_archive/case-7.bin"),
        ),
        (
            include_str!("testdata/legacy_archive/case-8.json"),
            include_bytes!("testdata/legacy_archive/case-8.bin"),
        ),
    ];

    fn temp_file() -> std::path::PathBuf {
        std::env::temp_dir().join(format!("state-disk-format-{}.bin", uuid::Uuid::new_v4()))
    }

    #[test]
    fn encode_legacy_matches_rkyv_32_bit_archives() {
        for (json, archive) in LEGACY_FIXTURES {
            let mut encoded = Vec::new();
            encode_legacy(&mut encoded, json.as_bytes()).unwrap();
            assert_eq!(encoded, archive, "fixture {json:?}");
        }
    }

    #[test]
    fn decode_legacy_reads_rkyv_32_bit_archives() {
        for (json, archive) in LEGACY_FIXTURES {
            assert_eq!(decode_legacy(archive).unwrap(), json);
        }
    }

    #[test]
    fn decode_legacy_rejects_truncated_or_out_of_bounds_archives() {
        let (_, archive) = LEGACY_FIXTURES[8];
        assert!(decode_legacy(&archive[..4]).is_err());
        assert!(decode_legacy(&archive[2..]).is_err());
        let mut shifted = archive.to_vec();
        let offset_at = shifted.len() - 4;
        let before_start = -(shifted.len() as i32);
        shifted[offset_at..].copy_from_slice(&before_start.to_le_bytes());
        assert!(decode_legacy(&shifted).is_err());
    }

    #[test]
    fn scope_within_limit_is_written_in_legacy_layout() {
        let (json, archive) = LEGACY_FIXTURES[8];
        let mut out = Vec::new();
        write_scope(&mut out, json.to_string()).unwrap();
        assert_eq!(out, archive);
    }

    #[test]
    fn scope_over_limit_round_trips_in_large_layout() {
        let json = serde_json::json!({"k": "x".repeat(100), "n": 1}).to_string();
        let mut out = Vec::new();
        write_scope_with_limit(&mut out, json.clone(), 16).unwrap();
        assert_eq!(out[..8], MAGIC);
        assert_eq!(out[8..12], LARGE_FORMAT_VERSION.to_le_bytes());
        let path = temp_file();
        std::fs::write(&path, &out).unwrap();
        let value: serde_json::Value = read_scope(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(value.to_string(), json);
    }

    #[test]
    fn read_scope_reads_legacy_files() {
        let (json, archive) = LEGACY_FIXTURES[8];
        let path = temp_file();
        std::fs::write(&path, archive).unwrap();
        let value: serde_json::Value = read_scope(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(
            value,
            serde_json::from_str::<serde_json::Value>(json).unwrap()
        );
    }

    #[test]
    fn read_scope_rejects_unknown_large_format_version() {
        let mut out = Vec::new();
        write_scope_with_limit(&mut out, "{\"a\":1}".into(), 0).unwrap();
        out[8..12].copy_from_slice(&2u32.to_le_bytes());
        let path = temp_file();
        std::fs::write(&path, &out).unwrap();
        let error = read_scope::<serde_json::Value>(&path).unwrap_err();
        std::fs::remove_file(&path).unwrap();
        assert!(
            error
                .to_string()
                .contains("unsupported large-format version 2")
        );
    }

    #[test]
    fn read_scope_rejects_truncated_large_format_body() {
        let mut out = Vec::new();
        write_scope_with_limit(&mut out, "{\"a\":\"long enough value\"}".into(), 0).unwrap();
        out.truncate(out.len() - 4);
        let path = temp_file();
        std::fs::write(&path, &out).unwrap();
        let result = read_scope::<serde_json::Value>(&path);
        std::fs::remove_file(&path).unwrap();
        assert!(result.is_err());
    }
}
