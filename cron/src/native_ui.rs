//! The cron worker's native app for the iii app (the authoring SOP is
//! `docs/sops/native-ui.md`): what runs next, every schedule on one time
//! axis, the week by hour, a schedule with its runs, and a new one as a
//! sentence, with five widgets for Home; and what the Chat shows where a
//! schedule was made or changed.
//!
//! Registers `cron::native-ui`: internal, with the `native_ui` descriptor in
//! its metadata, serving `{path: "cron/native.js"}`. The bundle and its
//! declarations are built from `native-ui/` by `build.rs` and embedded at
//! compile time, as the console UI in `ui.rs` is.
//!
//! The app has no timezone data: every local time it writes comes from the
//! `clock` of [`crate::schedules`]'s answers.

use std::sync::Arc;

use iii_native_ui::{NativeUi, NativeUiHandle};
use iii_sdk::IIIClient;

pub const BUNDLE_PATH: &str = "cron/native.js";

/// `Countdown`, `Timeline`, `HeatGrid`, `Sentence` and `TimePicker` are
/// catalogue 5: an older iii app says it needs a newer one.
pub const CATALOG: u32 = 5;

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

/// The message's declaration, from the same build.
const MESSAGES: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/native-ui/dist/native.messages.json"
));

fn native_ui() -> NativeUi {
    NativeUi::new("cron")
        .app(
            "Cron",
            "clock",
            "What runs next, how it went, and new schedules in a sentence.",
        )
        .bundle(BUNDLE_PATH, BUNDLE)
        .catalog(CATALOG)
        .widgets(WIDGETS)
        .messages(MESSAGES)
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
        assert_eq!(native_ui().function_id(), "cron::native-ui");
        let meta = native_ui().metadata();
        assert_eq!(meta["internal"], true);
        let app = &meta["native_ui"];
        assert_eq!(app["app"]["title"], "Cron");
        assert_eq!(app["bundle"]["path"], BUNDLE_PATH);
        assert_eq!(app["bundle"]["hash"], iii_native_ui::sha256_hex(BUNDLE));
        assert_eq!(app["catalog"], CATALOG);
        let widgets: Vec<_> = app["widgets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|widget| widget["id"].as_str().unwrap())
            .collect();
        assert_eq!(widgets, ["next", "today", "soon", "last", "day"]);
        // An older iii app shows the pages, and the rows of the calls where
        // the message would be.
        let messages = app["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0]["id"], "schedule");
        assert_eq!(messages[0]["catalog"], 10);
    }

    /// A function renamed here and not there would be a page that never
    /// loads.
    #[test]
    fn the_app_calls_functions_this_worker_has() {
        let served: Vec<_> = build_manifest()
            .functions
            .iter()
            .map(|function| function.id)
            .collect();
        let quoted = |text: &str| -> Vec<String> {
            text.split(['"', '\'', '`'])
                .filter(|word| word.starts_with("cron::"))
                .map(str::to_string)
                .collect()
        };
        let mut called = quoted(BUNDLE);
        for widget in serde_json::from_str::<Vec<Value>>(WIDGETS).unwrap() {
            called.extend(quoted(&widget.to_string()));
        }
        called.extend(quoted(MESSAGES));
        assert!(called.len() > 10, "{called:?}");
        for id in called {
            assert!(served.contains(&id.as_str()), "{id} is not served");
        }
    }
}
