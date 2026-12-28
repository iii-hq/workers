//! The checks of `EPOCH` and `keys/` (see `src/keys.rs`). Shared by
//! `build.rs` (which fails the build on any error) and the unit tests of
//! `src/keys.rs` (`#[path]`), so that every refusal is tested. Pure: no file
//! access here.

use sha2::{Digest, Sha256};

/// The public key of the TEST-ONLY key pair of `tests/vectors/` (its private
/// key is in the repository): never a release key.
pub const TEST_ONLY_PUBLIC_HEX: &str =
    "11931fae7bf2b18091f3555ce5dc338bd57a6da20e1956d764cd755229d9a855";

/// The only file in `keys/` that is not a key.
pub const GITKEEP: &str = ".gitkeep";

/// `EPOCH`: one canonical decimal u32 (`0` or `[1-9][0-9]*`), at least 1,
/// then exactly one LF.
pub fn parse_epoch_file(text: &[u8]) -> Result<u32, String> {
    let bad = || format!("EPOCH must be one decimal u32 >= 1 and LF, got {text:?}");
    let digits = text.strip_suffix(b"\n").ok_or_else(bad)?;
    let canonical = match digits {
        [b'1'..=b'9', rest @ ..] => rest.len() < 10 && rest.iter().all(u8::is_ascii_digit),
        _ => false,
    };
    if !canonical {
        return Err(bad());
    }
    std::str::from_utf8(digits)
        .ok()
        .and_then(|d| d.parse::<u32>().ok())
        .ok_or_else(bad)
}

/// One entry of `keys/`. `Ok(None)` for [`GITKEEP`] (a regular file);
/// `Ok(Some((id, public)))` for `release-<id>.pub`, a regular file (not a
/// symlink) of 64 lowercase hex digits and LF whose `sha256[..8]` is `<id>`,
/// and not the test-only key. Anything else is an error.
pub fn check_key_entry(
    name: &str,
    is_regular_file: bool,
    content: &[u8],
) -> Result<Option<(String, [u8; 32])>, String> {
    if !is_regular_file {
        return Err(format!("keys/{name} is not a regular file"));
    }
    if name == GITKEEP {
        return Ok(None);
    }
    let id = name
        .strip_prefix("release-")
        .and_then(|n| n.strip_suffix(".pub"))
        .filter(|id| id.len() == 16 && lower_hex(id.as_bytes()))
        .ok_or_else(|| format!("keys/{name}: only release-<16 lowercase hex>.pub"))?;
    let hex = content
        .strip_suffix(b"\n")
        .filter(|h| h.len() == 64 && lower_hex(h))
        .ok_or_else(|| format!("keys/{name}: 64 lowercase hex and LF"))?;
    if hex == TEST_ONLY_PUBLIC_HEX.as_bytes() {
        return Err(format!(
            "keys/{name}: the test-only key is never a release key"
        ));
    }
    let mut public = [0u8; 32];
    for (i, pair) in hex.chunks_exact(2).enumerate() {
        public[i] = nibble(pair[0]) << 4 | nibble(pair[1]);
    }
    let digest = Sha256::digest(public);
    let actual: String = digest[..8].iter().map(|b| format!("{b:02x}")).collect();
    if actual != id {
        return Err(format!(
            "keys/{name}: the id is not sha256(key)[..8] ({actual})"
        ));
    }
    Ok(Some((id.to_string(), public)))
}

/// The Rust expression of `RELEASE_KEYS`: the keys sorted by id.
pub fn release_keys_code(mut keys: Vec<(String, [u8; 32])>) -> String {
    keys.sort();
    let mut code = String::from("&[\n");
    for (id, public) in keys {
        let bytes: Vec<String> = public.iter().map(|b| format!("0x{b:02x}")).collect();
        code.push_str(&format!(
            "    crate::keys::TrustedKey {{ id: crate::keys::KeyId(*b\"{id}\"), public: [{}] }},\n",
            bytes.join(", ")
        ));
    }
    code.push(']');
    code
}

fn lower_hex(s: &[u8]) -> bool {
    s.iter().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn nibble(c: u8) -> u8 {
    match c {
        b'0'..=b'9' => c - b'0',
        _ => c - b'a' + 10,
    }
}
