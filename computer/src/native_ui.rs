//! Native app of the computer worker for the iii app (authoring SOP:
//! `docs/sops/native-ui.md`).
//!
//! Registers `computer::native-ui`: internal, with the `native_ui` descriptor
//! in its metadata, and serving the bundle built from `native-ui/`. The app
//! shows the open desktops with what agents did on each, the live screen of
//! one (a RemoteScreen fed by `computer::on-frame-changed`), and lets a person
//! take control of it (`computer::control::take`), from a phone to a Mac.
//!
//! `III_COMPUTER_NATIVE_UI_WATCH=1` serves each new build while an app is open.

use std::sync::Arc;

use iii_native_ui::{NativeUi, NativeUiHandle};
use iii_sdk::IIIClient;

pub const BUNDLE_PATH: &str = "computer/native.js";

/// Built by `build.rs` (`buildNativeUi` over `native-ui/`).
const BUNDLE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/native-ui/dist/native.js"
));

pub fn native_ui() -> NativeUi {
    NativeUi::new("computer")
        .app(
            "Computer",
            "monitor",
            "The desktops agents work on: watch them live, see what was done, take control.",
        )
        .bundle(BUNDLE_PATH, BUNDLE)
        // The same number as `defineApp({ catalog })` in native-ui/src/app.tsx.
        .catalog(3)
}

/// Register the computer worker's native app. Call once, after the
/// `computer::*` functions are registered; keep the handle for the life of
/// the worker (the dev watcher replaces the registration through it).
pub fn register(iii: &Arc<IIIClient>) -> NativeUiHandle {
    native_ui().register(iii)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builder_accepts_the_app() {
        // The builder panics on anything the iii app would refuse (title,
        // icon, blurb, path, size).
        assert_eq!(native_ui().function_id(), "computer::native-ui");
    }

    #[test]
    fn embedded_bundle_is_a_native_ui_app() {
        assert!(!BUNDLE.is_empty(), "native-ui/dist/native.js is empty");
        // One IIFE with the SDK runtime: it defines __vm_receive for the host.
        assert!(
            BUNDLE.contains("__vm_receive"),
            "built native.js looks wrong (no __vm_receive)"
        );
        assert!(
            BUNDLE.len() <= iii_native_ui::MAX_BUNDLE_BYTES,
            "native.js is above the app's 1 MiB limit"
        );
    }

    #[test]
    fn descriptor_carries_the_app_and_the_bundle_hash() {
        let meta = native_ui().metadata();
        assert_eq!(meta["internal"], true);
        let d = &meta["native_ui"];
        assert_eq!(d["v"], 1);
        assert_eq!(d["app"]["title"], "Computer");
        assert_eq!(d["app"]["icon"], "monitor");
        assert_eq!(d["bundle"]["path"], BUNDLE_PATH);
        assert_eq!(d["bundle"]["hash"], iii_native_ui::sha256_hex(BUNDLE));
        assert_eq!(d["bundle"]["size"], BUNDLE.len());
        assert_eq!(d["catalog"], 3);
        assert_eq!(d["dev"], false);
    }
}
