//! Exercise the real Voice binary and registry, without a speech provider.
use std::process::Command;

#[test]
fn pronunciation_hints_and_replacements_require_the_configured_worker() {
    let Some(engine) = std::env::var_os("III_ENGINE_BIN") else {
        assert!(
            std::env::var("CI").as_deref() != Ok("true"),
            "CI requires III_ENGINE_BIN"
        );
        eprintln!("skipping: set III_ENGINE_BIN to run the dictionary check");
        return;
    };
    let status = Command::new("node")
        .arg("scripts/test_dictionary.mjs")
        .arg(engine)
        .arg(env!("CARGO_BIN_EXE_voice"))
        .status()
        .expect("run dictionary check with Node 22 or later");
    assert!(status.success(), "dictionary check failed: {status}");
}
