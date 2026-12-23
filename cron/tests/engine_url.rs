//! Which engine the e2e tests may connect to: the one they are given, never a
//! default, and not one on the default port unless that is asked for.

mod common;

use common::engine::{DEFAULT_PORT, engine_url};

#[test]
fn without_a_url_there_is_no_engine_to_test_against() {
    let why = engine_url(None, false).expect_err("no default");
    assert!(why.contains("III_ENGINE_WS_URL"), "{why}");
    assert!(engine_url(Some("  "), true).is_err());
}

#[test]
fn the_default_port_is_refused_unless_asked_for() {
    for url in [
        format!("ws://127.0.0.1:{DEFAULT_PORT}"),
        format!("ws://localhost:{DEFAULT_PORT}/"),
        format!("wss://[::1]:{DEFAULT_PORT}/ws?x=1"),
    ] {
        let why = engine_url(Some(&url), false).expect_err(&url);
        assert!(why.contains("III_E2E_ALLOW_DEFAULT_PORT=1"), "{why}");
        assert_eq!(engine_url(Some(&url), true).as_deref(), Ok(url.as_str()));
    }
}

#[test]
fn an_engine_on_another_port_is_used_as_given() {
    for url in [
        "ws://127.0.0.1:49961",
        "ws://127.0.0.1:491340",
        "ws://engine.test",
    ] {
        assert_eq!(engine_url(Some(url), false).as_deref(), Ok(url));
    }
}
