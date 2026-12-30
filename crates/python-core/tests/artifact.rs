use iii_python_core::artifact;

#[test]
fn embedded_zip_matches_pinned_size_and_digest_constant() {
    // sha2 is a build-dependency only and unavailable here. build.rs
    // verified the digest and wrote it to OUT_DIR/python-wasi.sha256, which
    // ZIP_SHA256 embeds via include_str!; asserting it against the pinned
    // literal proves the build-time verification ran and produced the
    // bytes we embedded.
    assert_eq!(artifact::PYTHON_WASI_ZIP.len(), 14_291_017);
    assert_eq!(
        artifact::ZIP_SHA256,
        "2e064d3fb8172471d39d741348efa722349c40b96301f69968dff714999c584b"
    );
}

#[test]
fn extraction_is_idempotent_and_yields_interpreter_and_stdlib() {
    let root = artifact::ensure_extracted().expect("first extraction");
    assert!(root.join("python.wasm").is_file());
    assert!(root.join("lib/python3.14/os.py").is_file());
    let again = artifact::ensure_extracted().expect("second call");
    assert_eq!(root, again);
}

#[test]
fn module_compiles_and_second_load_hits_cwasm_cache() {
    let root = artifact::ensure_extracted().unwrap();
    let engine = artifact::sandbox_engine().unwrap();
    let _m = artifact::load_module(&engine, &root).expect("cold compile");
    let cwasm = root.join(format!(
        "python-wasmtime-{}.cwasm",
        artifact::WASMTIME_VERSION
    ));
    assert!(
        cwasm.is_file(),
        "compile must persist a cwasm next to the artifact"
    );
    let _m2 = artifact::load_module(&engine, &root).expect("warm load");
}

/// A new wasmtime changes the cwasm key, so a cache directory filled ahead of
/// time and then made read-only must still boot, without its cache.
#[cfg(unix)]
#[test]
fn module_loads_when_the_cache_directory_is_read_only() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt as _;

    let extracted = artifact::ensure_extracted().unwrap();
    let root = tempfile::tempdir().unwrap();
    fs::copy(
        extracted.join("python.wasm"),
        root.path().join("python.wasm"),
    )
    .unwrap();
    fs::set_permissions(root.path(), fs::Permissions::from_mode(0o555)).unwrap();
    // The superuser writes there anyway, and then there is nothing to test.
    let read_only = tempfile::tempfile_in(root.path()).is_err();

    let engine = artifact::sandbox_engine().unwrap();
    let loaded = artifact::load_module(&engine, root.path());

    // Restored so the tempdir can remove itself.
    fs::set_permissions(root.path(), fs::Permissions::from_mode(0o755)).unwrap();
    if read_only {
        loaded.expect("an unwritable cache must not fail the load");
    }
}

/// wasmtime compares only its major when it loads a cwasm, so this constant
/// is what keeps a module an older patch release compiled from being reused.
#[test]
fn cwasm_key_is_the_pinned_wasmtime() {
    let pin = format!(
        "wasmtime = {{ version = \"={}\"",
        artifact::WASMTIME_VERSION
    );
    assert!(include_str!("../Cargo.toml").contains(&pin), "{pin}");
}
