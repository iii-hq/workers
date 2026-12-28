//! What is typed on a device, passwords included, stays in the call that
//! carries it: no trace and no error of this worker holds it.

use serde::de::{DeserializeOwned, Error as _};
use serde::{Deserialize, Deserializer};
use serde_json::Value;

/// Turns off the payloads iii-sdk records on every handler's span. Always,
/// whatever the environment says.
///
/// # Safety
/// The entire process must be single-threaded.
pub unsafe fn disable_trace_payloads() {
    // SAFETY: the caller guarantees the process is single-threaded.
    unsafe { std::env::set_var("III_DISABLE_TRACE_PAYLOADS", "1") };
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

pub fn text<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    quietly(deserializer, "`text` must be a string")
}

pub fn keys<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<String>, D::Error> {
    quietly(deserializer, "`keys` must be an array of strings")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::wire::{KeyInput, TypeInput};

    #[test]
    fn an_error_does_not_repeat_what_was_typed() {
        let text = serde_json::from_value::<TypeInput>(json!({ "device": "d", "text": 4821 }));
        let keys = serde_json::from_value::<KeyInput>(json!({ "device": "d", "keys": "hunter2" }));
        for error in [
            text.map(|_| ()).unwrap_err().to_string(),
            keys.map(|_| ()).unwrap_err().to_string(),
        ] {
            assert!(error.contains("must be"), "{error}");
            assert!(
                !error.contains("4821") && !error.contains("hunter2"),
                "{error}"
            );
        }
    }
}
