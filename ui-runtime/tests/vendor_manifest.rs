//! vendor/ is the iii app's native/, byte for byte (app projects/worker-ui-on-engine D2): every file matches
//! vendor/MANIFEST.sha256, and the manifest lists every file. Re-vendor with scripts/vendor-iiiui.sh.

use std::collections::BTreeSet;
use std::path::Path;

#[test]
fn vendored_files_match_the_manifest() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("vendor");
    let manifest = std::fs::read_to_string(root.join("MANIFEST.sha256")).unwrap();
    let mut listed = BTreeSet::new();
    for line in manifest
        .lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
    {
        let (hash, path) = line.split_once("  ").expect("sha256  path");
        let bytes = std::fs::read(root.join(path)).unwrap_or_else(|e| panic!("{path}: {e}"));
        assert_eq!(
            iii_ui_runtime::sha256_hex(&bytes),
            hash,
            "{path} differs from the app's copy: re-vendor it with scripts/vendor-iiiui.sh"
        );
        listed.insert(path.to_string());
    }
    let mut present = BTreeSet::new();
    for dir in ["iiiui", "quickjs", "windows"] {
        files_in(&root, dir, &mut present);
    }
    assert_eq!(
        listed, present,
        "the manifest and vendor/ list different files"
    );
    assert!(
        manifest.starts_with("# app "),
        "the manifest names the app's commit"
    );
}

/// Every file under `root/dir`, as a `/`-separated path relative to `root` (windows/ has sys/time.h).
fn files_in(root: &Path, dir: &str, out: &mut BTreeSet<String>) {
    for entry in std::fs::read_dir(root.join(dir)).unwrap() {
        let entry = entry.unwrap();
        let path = format!("{dir}/{}", entry.file_name().to_string_lossy());
        if entry.file_type().unwrap().is_dir() {
            files_in(root, &path, out);
        } else {
            out.insert(path);
        }
    }
}
