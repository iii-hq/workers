//! The team chat as a native app for the iii app (`docs/sops/native-ui.md`), on a phone, a tablet or a Mac.
//!
//! Registers `chat-client::native-ui`, internal, which serves the bundle that `build.rs` makes from `native-ui/`.

use std::sync::Arc;

use iii_native_ui::{NativeUi, NativeUiHandle};
use iii_sdk::IIIClient;

const BUNDLE_PATH: &str = "chat-client/native.js";

/// Sharing and saving a file that only this worker can open: an older iii app says it needs a newer one.
const CATALOG: u32 = 7;

const BUNDLE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/native-ui/dist/native.js"
));

fn native_ui() -> NativeUi {
    NativeUi::new("chat-client")
        .app(
            "Team chat",
            "messages-square",
            "Channels and private messages, only for your team.",
        )
        .bundle(BUNDLE_PATH, BUNDLE)
        .catalog(CATALOG)
}

/// Call once, after the functions it calls are registered.
pub fn register(iii: &Arc<IIIClient>) -> NativeUiHandle {
    native_ui().register(iii)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_descriptor_carries_the_app() {
        // The builder panics on anything the iii app would refuse.
        assert_eq!(native_ui().function_id(), "chat-client::native-ui");
        let app = &native_ui().metadata()["native_ui"];
        assert_eq!(app["bundle"]["hash"], iii_native_ui::sha256_hex(BUNDLE));
        assert_eq!(app["catalog"], CATALOG);
        assert!(BUNDLE.contains("__vm_receive"));
    }
}
