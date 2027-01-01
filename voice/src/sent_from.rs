//! Which device and app somebody speaks on, passed on with each of their
//! messages (`options.from` of `harness::send`), so that "here" in their words
//! means that device. A claim of the app, never a proof: nothing here reads it.
//! A harness that doesn't know it lets it be.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// The device and app the person speaks on, as `options.from` of
/// `harness::send` takes it. Send what is known; no address, no place.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SentFrom {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<Device>,
    /// Its operating system: `macOS`, `Android`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system: Option<String>,
    /// The app: `iii in Chrome`, `iii Mobile`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Device {
    /// What the person calls it. Only when they named it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// `computer`, `phone`, `tablet`, or the app's own word.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub form: Option<String>,
}

/// Put it into the `options` of a message. Without one they stay as they are.
pub fn put(from: Option<&SentFrom>, options: &mut Value) {
    if let Some(from) = from {
        options["from"] = json!(from);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_is_known_goes_along() {
        let from = json!({ "device": { "form": "phone" }, "app": "iii Mobile" });
        let read: SentFrom = serde_json::from_value(from.clone()).unwrap();
        let mut options = json!({ "voice": {}, "from": { "app": "Home" } });
        put(None, &mut options);
        assert_eq!(options["from"], json!({ "app": "Home" }));
        put(Some(&read), &mut options);
        assert_eq!(options, json!({ "voice": {}, "from": from }));
    }
}
