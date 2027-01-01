//! What the iii app's Chat shows for a query whose rows are the answer (the
//! authoring SOP is `docs/sops/native-ui.md`): bars or a small table, with the
//! columns that look private hidden.
//!
//! Registers `database::native-ui`: internal, with the `native_ui` descriptor
//! in its metadata, serving `{path: "database/native.js"}`. The bundle and the
//! declaration of the message are built from `native-ui/` by `build.rs` and
//! embedded at compile time, as the console UI in `ui.rs` is.
//!
//! The descriptor has no app: this bundle has no page to open.

use std::sync::Arc;

use iii_native_ui::{NativeUi, NativeUiHandle};
use iii_sdk::IIIClient;

pub const BUNDLE_PATH: &str = "database/native.js";

/// Built by `build.rs` (`buildNativeUi` over `native-ui/`).
const BUNDLE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/native-ui/dist/native.js"
));

/// The message's declaration, which the same build writes next to it.
const MESSAGES: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/native-ui/dist/native.messages.json"
));

fn native_ui() -> NativeUi {
    NativeUi::new("database")
        .bundle(BUNDLE_PATH, BUNDLE)
        .messages(MESSAGES)
}

/// Registers it. Call once, after `database::query`; keep
/// the handle for the life of the worker.
pub fn register(iii: &Arc<IIIClient>) -> NativeUiHandle {
    native_ui().register(iii)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_descriptor_has_the_message_and_no_app() {
        // The builder panics on anything the iii app would refuse.
        assert_eq!(native_ui().function_id(), "database::native-ui");
        let meta = native_ui().metadata();
        assert_eq!(meta["internal"], true);
        let ui = &meta["native_ui"];
        assert!(ui.get("app").is_none());
        assert_eq!(ui["bundle"]["path"], BUNDLE_PATH);
        assert_eq!(ui["bundle"]["hash"], iii_native_ui::sha256_hex(BUNDLE));
        assert_eq!(ui["messages"].as_array().unwrap().len(), 1);
        assert_eq!(ui["messages"][0]["id"], "rows");
        assert_eq!(ui["messages"][0]["when"], "done");
        assert_eq!(ui["messages"][0]["catalog"], 10);
    }

    /// Another name in main.rs would be a message that never shows.
    #[test]
    fn the_message_names_a_function_this_worker_registers() {
        let messages: serde_json::Value = serde_json::from_str(MESSAGES).unwrap();
        assert_eq!(messages[0]["of"], serde_json::json!(["database::query"]));
        // It asks for nothing by itself: what it shows is what the call said.
        assert!(messages[0].get("reads").is_none());
        assert!(include_str!("main.rs").contains("\"database::query\""));
    }
}
