//! The computer worker's native app for the iii app (the authoring SOP is
//! `docs/sops/native-ui.md`): the wall of screens, one computer live, the
//! wheel, what was done on each with the screen before and after, a task that
//! asks, and the widgets for Home.
//!
//! Registers `computer::native-ui`: internal, with the `native_ui` descriptor
//! in its metadata, serving `{path: "computer/native.js"}`. The bundle and
//! the widgets' declarations are built from `native-ui/` by `build.rs` and
//! embedded at compile time, as the console UI in `ui.rs` is.
//!
//! No picture of a screen passes through the script: the app fetches them
//! from `computer::journal::picture`, and the live screen from
//! `computer::on-frame-event`.

use std::sync::Arc;

use iii_native_ui::{NativeUi, NativeUiHandle};
use iii_sdk::IIIClient;

pub const BUNDLE_PATH: &str = "computer/native.js";

/// Pictures as files, with a region, a pointer and zoom, are catalogue 6: an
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
    NativeUi::new("computer")
        .app(
            "Computer",
            "monitor",
            "See your computers’ screens, take the wheel, and see what was done on them.",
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

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn the_descriptor_carries_the_app_and_its_widgets() {
        // The builder panics on anything the iii app would refuse.
        assert_eq!(native_ui().function_id(), "computer::native-ui");
        let meta = native_ui().metadata();
        assert_eq!(meta["internal"], true);
        let app = &meta["native_ui"];
        assert_eq!(app["app"]["title"], "Computer");
        assert_eq!(app["bundle"]["path"], BUNDLE_PATH);
        assert_eq!(app["bundle"]["hash"], iii_native_ui::sha256_hex(BUNDLE));
        // Written out: an app of catalogue 5 has to say that it is too old for this one.
        assert_eq!(app["catalog"], 6);
        assert!(!app["widgets"].as_array().unwrap().is_empty());
    }

    /// A function renamed here and not there would be a page that never
    /// loads.
    #[test]
    fn the_app_calls_functions_this_worker_has() {
        let mut served: BTreeSet<&str> = crate::functions::catalog()
            .iter()
            .map(|function| function.function_id)
            .collect();
        served.extend(crate::events::EventKind::all().map(|kind| kind.function_id()));
        served.insert(crate::frames::ON_FRAME_EVENT_FN);
        let called: BTreeSet<&str> = [BUNDLE, WIDGETS]
            .iter()
            .flat_map(|text| text.split(['"', '\'', '`']))
            .filter(|word| word.starts_with("computer::"))
            .collect();
        assert!(called.len() > 15, "{called:?}");
        for id in called {
            assert!(served.contains(id), "{id} is not served");
        }
    }
}
