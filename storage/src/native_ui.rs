//! What the iii app's Chat shows where a file was put in a bucket (the
//! authoring SOP is `docs/sops/native-ui.md`): the picture, the video or the
//! file by its name, with its link and Open.
//!
//! Registers `storage::native-ui`: internal, with the `native_ui` descriptor
//! in its metadata, serving `{path: "storage/native.js"}`. The bundle and the
//! declaration of the message are built from `native-ui/` by `build.rs` and
//! embedded at compile time, as the console UI in `ui.rs` is.
//!
//! The descriptor has no app: Storage is a screen of the iii app's already,
//! and this bundle has no page to open.
//!
//! Its own pages are being built (`native-ui/src/screens.tsx`) and nothing
//! released may show them. They need both halves of a switch: a debug build
//! of this worker, and `III_STORAGE_SCREENS` naming the bundle that
//! `pnpm run screens` writes. A release build has no code that reads it.

use std::sync::Arc;

use iii_native_ui::{NativeUi, NativeUiHandle};
use iii_sdk::IIIClient;

pub const BUNDLE_PATH: &str = "storage/native.js";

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
    NativeUi::new("storage")
        .bundle(BUNDLE_PATH, BUNDLE)
        .messages(MESSAGES)
}

/// Names the bundle with the pages: a directory with `native.js`, polled as
/// `III_STORAGE_NATIVE_UI_WATCH` is.
#[cfg(debug_assertions)]
const SCREENS_ENV: &str = "III_STORAGE_SCREENS";

/// The catalogue the pages ask for, as their script says it: the number is
/// written there and nowhere else.
#[cfg(debug_assertions)]
fn pages_catalog() -> u32 {
    let script = include_str!("../native-ui/src/screens.tsx");
    let said = script.split("\nconst CATALOG = ").nth(1);
    let number = said.and_then(|s| s.lines().next());
    number
        .and_then(|n| n.parse().ok())
        .expect("screens.tsx says its catalogue")
}

/// The descriptor of the pages in work: the only place that gives it an app.
/// It takes the place of the iii app's own Storage: an app that can't draw it
/// keeps that one, and has the message.
#[cfg(debug_assertions)]
fn screens() -> NativeUi {
    native_ui()
        .app("Storage", "hard-drive", "Buckets and files on this engine.")
        .catalog(pages_catalog())
        .replaces("storage")
        .watch_env(SCREENS_ENV)
}

/// Registers it. Call once, after the functions the message reads from; keep
/// the handle for the life of the worker.
pub fn register(iii: &Arc<IIIClient>) -> NativeUiHandle {
    #[cfg(debug_assertions)]
    if std::env::var_os(SCREENS_ENV).is_some() {
        tracing::warn!("{SCREENS_ENV} is set: this worker shows its unfinished pages");
        return screens().register(iii);
    }
    native_ui().register(iii)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_descriptor_has_the_message_and_no_app() {
        // The builder panics on anything the iii app would refuse.
        assert_eq!(native_ui().function_id(), "storage::native-ui");
        let meta = native_ui().metadata();
        assert_eq!(meta["internal"], true);
        let ui = &meta["native_ui"];
        assert!(ui.get("app").is_none());
        assert_eq!(ui["v"], 1);
        assert_eq!(ui["bundle"]["path"], BUNDLE_PATH);
        assert_eq!(ui["bundle"]["hash"], iii_native_ui::sha256_hex(BUNDLE));
        assert_eq!(ui["messages"].as_array().unwrap().len(), 1);
        assert_eq!(ui["messages"][0]["id"], "file");
        assert_eq!(ui["messages"][0]["when"], "done");
        assert_eq!(ui["messages"][0]["catalog"], 10);
        // What it shows before anybody touches it: without this the iii app draws no picture.
        let reads = &ui["messages"][0]["reads"];
        assert_eq!(reads, &serde_json::json!(["storage::readForMessage"]));
    }

    #[cfg(debug_assertions)]
    #[test]
    fn only_the_switch_gives_it_an_app() {
        let ui = &screens().metadata()["native_ui"];
        assert_eq!(ui["app"]["title"], "Storage");
        assert_eq!(ui["v"], 2);
        assert_eq!(ui["replaces"], "storage");
        assert_eq!(ui["messages"].as_array().unwrap().len(), 1);
        // Newer than the message's, or an app that draws only that one would
        // take the pages for its own.
        assert!(ui["catalog"].as_u64() > ui["messages"][0]["catalog"].as_u64());
    }

    /// A function renamed in main.rs and not in the message would be a
    /// message that never shows, or a picture that never comes.
    #[test]
    fn the_message_names_functions_this_worker_registers() {
        let main = include_str!("main.rs");
        let named: std::collections::BTreeSet<&str> = [BUNDLE, MESSAGES]
            .iter()
            .flat_map(|text| text.split(['"', '\'', '`']))
            .filter(|word| word.starts_with("storage::"))
            .collect();
        assert!(named.contains("storage::readForMessage"), "{named:?}");
        assert!(named.contains("storage::putObject"), "{named:?}");
        for id in named {
            assert!(main.contains(&format!("\"{id}\"")), "{id} isn't registered");
        }
    }
}
