// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! The build-kind marker the release sign job reads in the raw adapter:
//! exactly one of the two is linked, by cfg `door_dev_sign` (every build but
//! `III_RELEASE_BUILD=1`). The markers are built from parts here so that only
//! `src/cli/app.rs` holds them as literals.

fn marker(kind: &str) -> Vec<u8> {
    ["iii-door-build", kind, "v1"].join(":").into_bytes()
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

/// This build's marker, and the one it must not carry.
fn kinds() -> (Vec<u8>, Vec<u8>) {
    if cfg!(door_dev_sign) {
        (marker("dev-self-sign"), marker("release"))
    } else {
        (marker("release"), marker("dev-self-sign"))
    }
}

#[test]
fn the_binary_carries_its_build_kind_only() {
    let binary = std::fs::read(env!("CARGO_BIN_EXE_sandbox-libkrun")).unwrap();
    let (this, other) = kinds();
    assert!(contains(&binary, &this));
    assert!(!contains(&binary, &other));
}

#[test]
fn the_long_version_names_the_build_kind() {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_sandbox-libkrun"))
        .arg("--version")
        .output()
        .unwrap();
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    let mut lines = text.lines();
    assert_eq!(
        lines.next(),
        Some(format!("sandbox-libkrun {}", env!("CARGO_PKG_VERSION")).as_str())
    );
    assert_eq!(lines.next().map(str::as_bytes), Some(kinds().0.as_slice()));
}
