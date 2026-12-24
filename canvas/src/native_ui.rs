//! The canvas worker's screens in the iii app (the authoring SOP is
//! `docs/sops/native-ui.md`).
//!
//! Registers `canvas::native-ui`: internal, with the `native_ui` descriptor in
//! its metadata, serving `{path: "canvas/native.js"}`. The bundle and the
//! declarations of its widgets for Home are built from `native-ui/` by
//! `build.rs` and embedded at compile time.

use std::sync::Arc;

use iii_native_ui::{NativeUi, NativeUiHandle};
use iii_sdk::IIIClient;

pub const BUNDLE_PATH: &str = "canvas/native.js";

/// The table of a canvas, its strokes and what plays in it are catalogue 7: an
/// older iii app says it needs a newer one.
pub const CATALOG: u32 = 7;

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
    NativeUi::new("canvas")
        .app(
            "Canvas",
            "layout-dashboard",
            "Screens an agent draws: play them, write notes on them, see them change.",
        )
        .bundle(BUNDLE_PATH, BUNDLE)
        .catalog(CATALOG)
        .widgets(WIDGETS)
}

/// Registers the screens. Call once, after the functions they call; keep the
/// handle for the life of the worker.
pub fn register(iii: &Arc<IIIClient>) -> NativeUiHandle {
    native_ui().register(iii)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::functions::catalog;

    #[test]
    fn the_descriptor_carries_the_screens() {
        // The builder panics on anything the iii app would refuse.
        assert_eq!(native_ui().function_id(), "canvas::native-ui");
        let meta = native_ui().metadata();
        assert_eq!(meta["internal"], true);
        assert_eq!(meta["native_ui"]["app"]["title"], "Canvas");
        assert_eq!(meta["native_ui"]["bundle"]["path"], BUNDLE_PATH);
        assert_eq!(meta["native_ui"]["catalog"], CATALOG);
        let widgets = meta["native_ui"]["widgets"].as_array().unwrap().iter();
        let widgets: Vec<_> = widgets
            .map(|widget| widget["id"].as_str().unwrap())
            .collect();
        assert_eq!(widgets, ["current", "canvases", "look", "kept"]);
    }

    /// A function renamed here and not there would be a page that never loads.
    #[test]
    fn the_screens_call_functions_this_worker_has() {
        let served: Vec<_> = catalog().iter().map(|spec| spec.function_id).collect();
        // What a widget's form asks is in its declaration.
        let called: Vec<_> = [BUNDLE, WIDGETS]
            .iter()
            .flat_map(|text| text.split(['"', '\'', '`']))
            .filter(|word| word.starts_with("canvas::"))
            .collect();
        assert!(called.len() > 10, "{called:?}");
        for id in called {
            assert!(served.contains(&id), "{id} is not served");
        }
    }
}
