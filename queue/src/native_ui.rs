//! The queue worker's native app for the iii app (the authoring SOP is
//! `docs/sops/native-ui.md`): what gave up and needs a person, a queue and
//! its last five minutes, a message with what is inside it and why each try
//! failed, putting it back, fixing it first or throwing it away, and a
//! queue's rules as a sentence, with six widgets for Home.
//!
//! Registers `queue::native-ui`: internal, with the `native_ui` descriptor in
//! its metadata, serving `{path: "queue/native.js"}`. The bundle and the
//! widgets' declarations are built from `native-ui/` by `build.rs` and
//! embedded at compile time.
//!
//! The app has no timezone data: every local time it writes comes from the
//! `clock` of [`crate::overview`]'s answer.

use std::sync::Arc;

use iii_native_ui::{NativeUi, NativeUiHandle};
use iii_sdk::IIIClient;

pub const BUNDLE_PATH: &str = "queue/native.js";

/// `DataGrid`'s `checked` and a page's `shortcuts` are catalogue 6: an older
/// iii app says it needs a newer one.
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
    NativeUi::new("queue")
        .app(
            "Queue",
            "layers",
            "What gave up and why, put back in a tap, and how fast the rest moves.",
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
    use serde_json::Value;

    use super::*;
    use crate::manifest::build_manifest;

    #[test]
    fn the_descriptor_carries_the_app_and_its_widgets() {
        // The builder panics on anything the iii app would refuse.
        assert_eq!(native_ui().function_id(), "queue::native-ui");
        let meta = native_ui().metadata();
        assert_eq!(meta["internal"], true);
        let app = &meta["native_ui"];
        assert_eq!(app["app"]["title"], "Queue");
        assert_eq!(app["bundle"]["path"], BUNDLE_PATH);
        assert_eq!(app["bundle"]["hash"], iii_native_ui::sha256_hex(BUNDLE));
        assert_eq!(app["catalog"], CATALOG);
        let widgets: Vec<_> = app["widgets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|widget| widget["id"].as_str().unwrap())
            .collect();
        assert_eq!(widgets, ["needs", "gave-up", "wait", "live", "all", "day"]);
    }

    /// A function renamed here and not there would be a page that never
    /// loads.
    #[test]
    fn the_app_calls_functions_this_worker_has() {
        let served = build_manifest().functions;
        let quoted = |text: &str| -> Vec<String> {
            text.split(['"', '\'', '`'])
                .filter(|word| word.starts_with("queue::"))
                .map(str::to_string)
                .collect()
        };
        let mut called = quoted(BUNDLE);
        for widget in serde_json::from_str::<Vec<Value>>(WIDGETS).unwrap() {
            called.extend(quoted(&widget.to_string()));
        }
        assert!(called.len() > 5, "{called:?}");
        for id in called {
            assert!(served.contains(&id), "{id} is not served");
            // It names any function to run: fixing a message goes through
            // `queue::replace`, sending one by hand through `queue::publish`.
            assert_ne!(id, crate::functions::QUEUE_ENQUEUE_FN_ID);
        }
    }
}
