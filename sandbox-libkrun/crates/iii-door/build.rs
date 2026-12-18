//! Compiles `EPOCH` and the reviewed release keys of `keys/` (see
//! `src/keys.rs`). Anything unexpected fails the build.

use sha2::{Digest, Sha256};
use std::{fmt::Write as _, fs, path::Path};

fn main() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=EPOCH");
    println!("cargo:rerun-if-changed=keys");
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());

    let epoch = fs::read_to_string(dir.join("EPOCH")).expect("iii-door: read EPOCH");
    let epoch = epoch
        .strip_suffix('\n')
        .filter(|e| canonical_decimal(e))
        .and_then(|e| e.parse::<u32>().ok())
        .unwrap_or_else(|| panic!("iii-door: EPOCH must be one decimal u32 and LF, got {epoch:?}"));
    assert!(epoch >= 1, "iii-door: EPOCH starts at 1");
    fs::write(out.join("epoch_min.rs"), format!("{epoch}\n")).unwrap();

    let mut keys = Vec::new();
    for entry in fs::read_dir(dir.join("keys")).expect("iii-door: read keys/") {
        let entry = entry.unwrap();
        let name = entry
            .file_name()
            .into_string()
            .expect("iii-door: keys/ names are UTF-8");
        if name == ".gitkeep" {
            continue;
        }
        let id = name
            .strip_prefix("release-")
            .and_then(|n| n.strip_suffix(".pub"))
            .filter(|id| id.len() == 16 && lower_hex(id))
            .unwrap_or_else(|| panic!("iii-door: keys/{name}: only release-<16 hex>.pub"));
        assert!(
            entry.file_type().unwrap().is_file(),
            "iii-door: keys/{name} is not a regular file"
        );
        let text = fs::read_to_string(entry.path()).unwrap();
        let hex = text
            .strip_suffix('\n')
            .filter(|h| h.len() == 64 && lower_hex(h))
            .unwrap_or_else(|| panic!("iii-door: keys/{name}: 64 lowercase hex and LF"));
        let public: Vec<u8> = (0..32)
            .map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap())
            .collect();
        let digest = Sha256::digest(&public);
        let actual: String = digest[..8].iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(
            actual, id,
            "iii-door: keys/{name}: the id is not sha256(key)[..8]"
        );
        keys.push((id.to_string(), public));
    }
    keys.sort();
    let mut code = String::from("&[\n");
    for (id, public) in keys {
        let bytes: Vec<String> = public.iter().map(|b| format!("0x{b:02x}")).collect();
        writeln!(
            code,
            "    crate::keys::TrustedKey {{ id: crate::keys::KeyId(*b\"{id}\"), public: [{}] }},",
            bytes.join(", ")
        )
        .unwrap();
    }
    code.push(']');
    fs::write(out.join("release_keys.rs"), code).unwrap();
}

fn canonical_decimal(s: &str) -> bool {
    s == "0"
        || (s.len() <= 10
            && s.starts_with(|c: char| ('1'..='9').contains(&c))
            && s.bytes().all(|b| b.is_ascii_digit()))
}

fn lower_hex(s: &str) -> bool {
    s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}
