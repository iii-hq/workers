//! Compiles `EPOCH` and the reviewed release keys of `keys/` (see
//! `src/keys.rs`). Anything unexpected fails the build; the checks are in
//! `build/keyfiles.rs` (unit-tested through `src/keys.rs`).

#[path = "build/keyfiles.rs"]
mod keyfiles;

use std::{fs, path::Path};

fn main() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=build/keyfiles.rs");
    println!("cargo:rerun-if-changed=EPOCH");
    println!("cargo:rerun-if-changed=keys");
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());

    // Neither EPOCH nor keys/ may be a symlink (it could point outside the
    // reviewed files).
    let kind = |name: &str| {
        fs::symlink_metadata(dir.join(name))
            .unwrap_or_else(|e| panic!("iii-door: {name}: {e}"))
            .file_type()
    };
    assert!(
        kind("EPOCH").is_file(),
        "iii-door: EPOCH must be a regular file"
    );
    assert!(
        kind("keys").is_dir(),
        "iii-door: keys/ must be a real folder"
    );

    let epoch = fs::read(dir.join("EPOCH")).expect("iii-door: read EPOCH");
    let epoch = keyfiles::parse_epoch_file(&epoch).unwrap_or_else(|e| panic!("iii-door: {e}"));
    fs::write(out.join("epoch_min.rs"), format!("{epoch}\n")).unwrap();

    let mut keys = Vec::new();
    for entry in fs::read_dir(dir.join("keys")).expect("iii-door: read keys/") {
        let entry = entry.unwrap();
        let name = entry
            .file_name()
            .into_string()
            .unwrap_or_else(|n| panic!("iii-door: keys/{n:?}: names are UTF-8"));
        // `DirEntry::file_type` does not follow a symlink: a link is refused.
        let regular = entry.file_type().unwrap().is_file();
        let content = if regular {
            fs::read(entry.path()).unwrap()
        } else {
            Vec::new()
        };
        if let Some(key) = keyfiles::check_key_entry(&name, regular, &content)
            .unwrap_or_else(|e| panic!("iii-door: {e}"))
        {
            keys.push(key);
        }
    }
    fs::write(
        out.join("release_keys.rs"),
        keyfiles::release_keys_code(keys),
    )
    .unwrap();
}
