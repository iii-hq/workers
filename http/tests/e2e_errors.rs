//! End-to-end coverage for the invoke-error 500 path: the worker must
//! propagate the invoked function's own structured error `code`/`message`
//! (an `Error::Remote`), not a hard-coded `INTERNAL_ERROR`, when
//! `expose_error_detail` is on.
//!
//! Mirrors the harness used by `e2e_routing.rs` -- see that file's module doc
//! for the connect-or-skip / per-test-worker rationale.

mod common;

use common::{backend, engine};
use serial_test::serial;

#[tokio::test]
#[serial]
async fn function_error_code_and_message_propagate_on_500() {
    let Some(iii) = engine::get_or_init().await else {
        return;
    };
    let boot = iii_http::boot::start(
        iii.clone(),
        iii_http::config::RestApiConfig {
            port: 0,
            host: "127.0.0.1".to_string(),
            expose_error_detail: Some(true),
            ..Default::default()
        },
    )
    .await
    .expect("http worker should boot");
    backend::register_erroring_backend(&iii, "/boom", "GET").await;
    common::wait_for_route(&boot.routes, "GET", "/boom").await;

    let url = format!("http://{}/boom", boot.local_addr);
    let resp = reqwest::Client::new().get(&url).send().await.unwrap();
    assert_eq!(resp.status(), 500);
    let v: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(v["error"]["code"], "CUSTOM_BOOM");
    assert_eq!(v["error"]["message"], "backend exploded");
    assert!(v["error"]["error_id"].is_string());

    boot.shutdown().await;
}
