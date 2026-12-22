//! The engine of a test that needs one: the one `III_URL` names, and never a
//! default. These tests register sentinel's own functions and make workers
//! fail, which whoever uses an engine would see in theirs. Port 49134, where
//! an engine listens unless told otherwise, is refused as well, unless
//! `III_E2E_ALLOW_DEFAULT_PORT=1`.

use std::io::Write;
use std::time::Duration;

const DEFAULT_PORT: u16 = 49134;

/// How long an engine that is named has to answer.
pub const ANSWERS_WITHIN: Duration = Duration::from_secs(10);

/// Asks until the answer is yes, and no longer than [`ANSWERS_WITHIN`]: a call
/// to an engine that is not there waits for its own timeout, which is longer.
pub async fn answers<F: Future<Output = bool>>(mut probe: impl FnMut() -> F) -> bool {
    let asking = async {
        loop {
            tokio::time::sleep(Duration::from_millis(250)).await;
            if probe().await {
                return;
            }
        }
    };
    tokio::time::timeout(ANSWERS_WITHIN, asking).await.is_ok()
}

/// The engine to test on, or why there is none.
pub fn engine_url(url: Option<&str>, allow_default_port: bool) -> Result<String, String> {
    let Some(url) = url.map(str::trim).filter(|url| !url.is_empty()) else {
        return Err("III_URL names no engine to test on".into());
    };
    if port_of(url) == Some(DEFAULT_PORT) && !allow_default_port {
        return Err(format!(
            "{url} is on port {DEFAULT_PORT}, the default engine's \
             (III_E2E_ALLOW_DEFAULT_PORT=1 allows it)"
        ));
    }
    Ok(url.to_string())
}

/// The port of a `ws://host:port/...` URL, when it names one.
fn port_of(url: &str) -> Option<u16> {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next()?;
    let (_, port) = authority.rsplit_once(':')?;
    port.parse().ok()
}

/// The engine the environment names, or why there is none.
pub fn named() -> Result<String, String> {
    let url = std::env::var("III_URL").ok();
    let allow = std::env::var("III_E2E_ALLOW_DEFAULT_PORT").as_deref() == Ok("1");
    engine_url(url.as_deref(), allow)
}

/// Ends a test that has no engine: it fails with `III_E2E_REQUIRE=1`.
pub fn skip_or_fail(test: &str, why: &str) {
    assert!(
        std::env::var("III_E2E_REQUIRE").as_deref() != Ok("1"),
        "III_E2E_REQUIRE is set and {test} can't run: {why}"
    );
    skipped(test, why);
}

/// A test that passes without testing anything says so on the terminal
/// itself, because `cargo test` hides what a passing test prints.
pub fn skipped(test: &str, why: &str) {
    let _ = writeln!(
        std::io::stderr(),
        "\n*** SKIPPED, NOT TESTED: {test}: {why}\n"
    );
}
