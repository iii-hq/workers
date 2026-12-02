//! Tests that change the process environment. They run one at a time on a
//! single thread, so no other thread reads the environment while it changes.

mod support;

use std::future::Future;
use std::sync::{Mutex, PoisonError};

use provider_antigravity::antigravity::Antigravity;
use provider_antigravity::provider::Provider;
use serde_json::{Value, json};
use support::*;

static ENV: Mutex<()> = Mutex::new(());

fn serial(test: impl Future<Output = ()>) {
    let _env = ENV.lock().unwrap_or_else(PoisonError::into_inner);
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(test);
}

fn set(key: &str, value: Option<&str>) {
    // SAFETY: `serial` holds ENV and the runtime has one thread: nothing else reads the environment now.
    unsafe {
        match value {
            Some(value) => std::env::set_var(key, value),
            None => std::env::remove_var(key),
        }
    }
}

/// Runs `test` with `vars` set (or unset), then puts the old values back.
async fn with_env<F: Future<Output = ()>>(vars: &[(&str, Option<&str>)], test: F) {
    let saved: Vec<(String, Option<String>)> = vars
        .iter()
        .map(|(key, _)| (key.to_string(), std::env::var(key).ok()))
        .collect();
    for (key, value) in vars {
        set(key, *value);
    }
    test.await;
    for (key, value) in &saved {
        set(key, value.as_deref());
    }
}

#[test]
fn iii_variables_never_reach_agy() {
    serial(with_env(
        &[("III_URL", Some("ws://should-not-leak"))],
        async {
            let sink = turn(json!({ "messages": user_turn("x") })).await;
            let report: Value = serde_json::from_str(&sink.text()).unwrap();
            assert_eq!(report["iiiEnv"], json!([]), "III_* must not reach agy");
        },
    ));
}

#[test]
fn status_credential_hints_follow_the_docs_an_api_key_needs_model_provider_gemini_and_no_key_value_leaks()
 {
    let vars = [("GEMINI_API_KEY", None), ("AGY_ADC_AUTH", None)];
    serial(with_env(&vars, async {
        let home = temp_dir("provider-antigravity-data");
        let data = home.join("data");
        std::fs::create_dir(&data).unwrap();
        let agent = Antigravity::with_dirs(shared(&fake_agy()), home.clone(), data.clone());
        let provider = Provider::new(iii_sdk::IIIClient::new(NOWHERE), agent);
        let status = || async { serde_json::to_value(provider.status().await).unwrap() };
        let credentials = || async { status().await["credentials"].clone() };

        assert_eq!(
            credentials().await,
            json!({ "token_file": false, "api_key": false, "adc": false })
        );
        set("GEMINI_API_KEY", Some("test-key-value-not-to-leak"));
        assert_eq!(
            credentials().await["api_key"],
            false,
            "GEMINI_API_KEY alone has no effect"
        );
        std::fs::write(data.join("settings.json"), "{ not json").unwrap();
        assert_eq!(
            credentials().await["api_key"],
            false,
            "a broken settings.json reads as unset"
        );
        std::fs::write(
            data.join("settings.json"),
            json!({ "modelProvider": "gemini" }).to_string(),
        )
        .unwrap();
        std::fs::write(data.join("antigravity-oauth-token"), "x").unwrap();
        set("AGY_ADC_AUTH", Some("true"));
        let result = status().await;
        assert_eq!(
            result["credentials"],
            json!({ "token_file": true, "api_key": true, "adc": true })
        );
        assert!(!result.to_string().contains("test-key-value-not-to-leak"));
        set("GEMINI_API_KEY", None);
        assert_eq!(
            credentials().await["api_key"],
            false,
            "modelProvider gemini without a key"
        );
        std::fs::remove_dir_all(&home).unwrap();
    }));
}
