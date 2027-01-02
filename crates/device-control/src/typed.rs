//! What is typed on a device, passwords included, stays in the call that
//! carries it: no trace, no log line and no error of this worker holds it, nor
//! the live picture.

use serde::de::{DeserializeOwned, Error as _};
use serde::{Deserialize, Deserializer};
use serde_json::Value;
use tracing::Metadata;

/// Turns off the payloads iii-sdk records on every handler's span
/// (`iii.invocation.input` and `iii.invocation.output`). Always, whatever the
/// environment says.
///
/// # Safety
/// The entire process must be single-threaded.
pub unsafe fn disable_trace_payloads() {
    // SAFETY: the caller guarantees the process is single-threaded.
    unsafe { std::env::set_var("III_DISABLE_TRACE_PAYLOADS", "1") };
}

/// Whether a log line may be written: the WebSocket library's own lines hold whole
/// messages, and stay off whatever `RUST_LOG` asks for.
pub fn may_log(line: &Metadata<'_>) -> bool {
    !is_the_websockets(line.target())
}

fn is_the_websockets(target: &str) -> bool {
    let library = target.split("::").next();
    matches!(library, Some("tungstenite" | "tokio_tungstenite"))
}

#[test]
fn the_websocket_librarys_lines_stay_off() {
    for target in [
        "tungstenite",
        "tungstenite::protocol::frame",
        "tokio_tungstenite",
    ] {
        assert!(is_the_websockets(target), "{target}");
    }
    assert!(!is_the_websockets("devices::leases"));
}

/// `T`, or an error that says what was expected and not what came: serde's own
/// repeats it (`invalid type: integer 4821`), which here is a PIN.
fn quietly<'de, D, T>(deserializer: D, expected: &str) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    let value = Value::deserialize(deserializer)?;
    serde_json::from_value(value).map_err(|_| D::Error::custom(expected))
}

/// Deserializes `text`.
pub fn text<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    quietly(deserializer, "`text` must be a string")
}

/// Deserializes `keys`.
pub fn keys<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<String>, D::Error> {
    quietly(deserializer, "`keys` must be an array of strings")
}
