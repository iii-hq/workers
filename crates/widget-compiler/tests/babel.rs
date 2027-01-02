//! The compiler against Babel's Solid preset, which builds every other screen
//! of iii: the same script, and the same messages to the app. Babel runs in
//! Node, which CI has and a person's machine may not.

use std::process::Command;

/// Runs a script of `tests/node` with the compiler's binary.
fn node(script: &str) {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/node/");
    let mut node = Command::new("node");
    node.arg(format!("{folder}{script}"))
        .arg(env!("CARGO_BIN_EXE_widget-compiler"));
    let ran = match node.output() {
        Ok(ran) => ran,
        Err(error) if std::env::var_os("CI").is_none() => {
            eprintln!("skipped, for there is no Node here: {error}");
            return;
        }
        Err(error) => panic!("Node is in CI: {error}"),
    };
    let said = String::from_utf8_lossy(&ran.stdout);
    let failed = String::from_utf8_lossy(&ran.stderr);
    assert!(ran.status.success(), "{said}{failed}");
}

#[test]
fn every_screen_of_the_repository_compiles_to_what_babel_makes() {
    node("babel.mjs");
}

#[test]
fn a_widget_draws_what_babels_draws() {
    node("drawn.mjs");
}
