//! The memory worker's native app for the iii app (the authoring SOP is
//! `docs/sops/native-ui.md`): what it knows as a book, what it learnt this
//! week, what is worth a look, what a chat would be told, one memory and a
//! new one, with widgets for Home.
//!
//! Registers `memory::native-ui`: internal, with the `native_ui` descriptor
//! in its metadata, serving `{path: "memory/native.js"}`. The bundle and the
//! widgets' declarations are built from `native-ui/` by `build.rs` and
//! embedded at compile time, as the console UI in `ui.rs` is.

use std::sync::Arc;

use iii_native_ui::{NativeUi, NativeUiHandle};
use iii_sdk::IIIClient;

pub const BUNDLE_PATH: &str = "memory/native.js";

/// `Diff` in words, a `Scroll` that snaps and `iii.chat` are catalogue 6: an
/// older iii app says it needs a newer one.
pub const CATALOG: u32 = 6;

/// Built by `build.rs` (`buildNativeUi` over `native-ui/`).
const BUNDLE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/native-ui/dist/native.js"
));

/// The widgets' declarations, which the same build writes next to it.
const WIDGETS: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/native-ui/dist/native.widgets.json"
));

fn native_ui() -> NativeUi {
    NativeUi::new("memory")
        .app(
            "Memory",
            "brain",
            "What your agents know about you and your work, and what they would be told.",
        )
        .bundle(BUNDLE_PATH, BUNDLE)
        .catalog(CATALOG)
        .widgets(WIDGETS)
}

/// Registers the app. Call once, after the functions it calls; keep the
/// handle for the life of the worker.
pub fn register(iii: &Arc<IIIClient>) -> NativeUiHandle {
    native_ui().register(iii)
}
