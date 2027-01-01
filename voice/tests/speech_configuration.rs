//! Exercise the file adapter and Voice startup on an isolated iii engine.
use std::process::Command;

#[test]
fn speech_configuration_on_a_real_engine() {
    let Some(engine) = std::env::var_os("III_ENGINE_BIN") else {
        assert!(
            std::env::var("CI").as_deref() != Ok("true"),
            "CI requires III_ENGINE_BIN"
        );
        eprintln!("skipping: set III_ENGINE_BIN to run the Voice configuration checks");
        return;
    };
    let status = Command::new("python3")
        .arg("scripts/test_speech_configuration.py")
        .arg(engine)
        .arg(env!("CARGO_BIN_EXE_voice"))
        .status()
        .expect("run speech configuration checks");
    assert!(status.success(), "configuration checks failed: {status}");
}
