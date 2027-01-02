//! Typed text in no trace, log line or error. A binary of its own: one test
//! changes the process environment, another the log.

use std::io::Write;
use std::sync::{Arc, Mutex};

use android::functions::{KeyInput, TypeInput};
use iii_device_control::typed::{disable_trace_payloads, may_log};
use serde_json::{Value, json};
use tracing_subscriber::filter::filter_fn;
use tracing_subscriber::prelude::*;

#[test]
fn payloads_stay_off_spans_whatever_the_environment_says() {
    // SAFETY: nothing else in this binary reads or writes the environment.
    unsafe {
        std::env::set_var("III_DISABLE_TRACE_PAYLOADS", "0");
        disable_trace_payloads();
    }
    let value = std::env::var("III_DISABLE_TRACE_PAYLOADS");
    assert_eq!(value.as_deref(), Ok("1"));
}

#[test]
fn an_input_of_the_wrong_type_is_refused_without_its_value() {
    let with = |field: &str, value: Value| {
        let mut input = json!({ "udid": "U1" });
        input[field] = value;
        input
    };
    let errors = [
        serde_json::from_value::<TypeInput>(with("text", json!(4821))).map(|_| ()),
        serde_json::from_value::<TypeInput>(with("text", json!(["4821"]))).map(|_| ()),
        serde_json::from_value::<KeyInput>(with("keys", json!("4821"))).map(|_| ()),
        serde_json::from_value::<KeyInput>(with("keys", json!([4821]))).map(|_| ()),
    ];
    for error in errors {
        let error = error.unwrap_err().to_string();
        assert!(error.contains("must be"), "{error}");
        assert!(!error.contains("4821"), "{error}");
    }
    // What reads today still does, and a missing field is named.
    let ok: TypeInput = serde_json::from_value(with("text", json!("hi"))).unwrap();
    assert_eq!(ok.text, "hi");
    let ok: KeyInput = serde_json::from_value(with("keys", json!(["cmd", "a"]))).unwrap();
    assert_eq!(ok.keys, ["cmd", "a"]);
    let missing = serde_json::from_value::<TypeInput>(json!({ "udid": "U1" })).map(|_| ());
    assert!(missing.unwrap_err().to_string().contains("`text`"));
}

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn the_log_holds_no_message_even_at_trace() {
    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish()
        .with(filter_fn(may_log));
    tracing::subscriber::with_default(subscriber, || {
        tracing::trace!(target: "tungstenite::protocol", "Received message hunter2");
        tracing::warn!(target: "tungstenite::protocol", "a warning with hunter2");
        tracing::warn!(target: "hyper", "another library's warning");
        tracing::trace!("our own line");
    });
    let log = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    assert!(!log.contains("hunter2"), "{log}");
    assert!(
        log.contains("another library's warning") && log.contains("our own line"),
        "{log}"
    );
}
