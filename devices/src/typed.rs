//! What is typed on a device, passwords included, stays in the call that
//! carries it: the same as for the other workers that drive a screen.

pub use iii_device_control::typed::{disable_trace_payloads, keys, text};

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
