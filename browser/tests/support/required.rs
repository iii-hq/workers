//! What an engine test needs before it can run: the `iii` engine, a Chromium,
//! ffmpeg for the ones that record.
//!
//! Without one the test returns early, so a machine that has neither still
//! builds and runs the rest. CI sets `BROWSER_TEST_REQUIRE_ENGINE`: there a
//! missing one fails the test, which would otherwise count as passed without
//! having run.

/// `found`, or a panic when it is missing and CI requires the engine tests.
pub fn required<T>(found: Option<T>, what: &str) -> Option<T> {
    assert!(
        found.is_some()
            || std::env::var_os("BROWSER_TEST_REQUIRE_ENGINE").is_none_or(|v| v.is_empty()),
        "BROWSER_TEST_REQUIRE_ENGINE is set but {what} is missing"
    );
    found
}
