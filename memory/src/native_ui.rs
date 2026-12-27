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

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;
    use crate::events::{ON_BANK_CHANGED_FN, ON_ITEM_CHANGED_FN};
    use crate::functions;

    #[test]
    fn the_descriptor_carries_the_app_and_its_widgets() {
        // The builder panics on anything the iii app would refuse.
        assert_eq!(native_ui().function_id(), "memory::native-ui");
        let meta = native_ui().metadata();
        assert_eq!(meta["internal"], true);
        let app = &meta["native_ui"];
        assert_eq!(app["app"]["title"], "Memory");
        assert_eq!(app["bundle"]["path"], BUNDLE_PATH);
        assert_eq!(app["bundle"]["hash"], iii_native_ui::sha256_hex(BUNDLE));
        assert_eq!(app["catalog"], CATALOG);
        let widgets: Vec<_> = app["widgets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|widget| widget["id"].as_str().unwrap())
            .collect();
        assert_eq!(
            widgets,
            [
                "today", "next", "still", "week", "you", "made", "latest", "ask"
            ]
        );
    }

    /// A function renamed here and not there would be a page that never
    /// loads.
    #[test]
    fn the_app_calls_functions_this_worker_has() {
        let catalog = functions::catalog();
        let mut served: Vec<_> = catalog.iter().map(|spec| spec.function_id).collect();
        served.extend([
            functions::journal::JOURNAL_ID,
            functions::correct::TRANSCRIPT_ID,
            functions::correct::CORRECT_ID,
            functions::MOVE_ID,
            functions::RESTORE_ID,
            functions::LOCAL_ONLY_ID,
            crate::configuration::CONFIG_FN_ID,
            ON_ITEM_CHANGED_FN,
            ON_BANK_CHANGED_FN,
        ]);
        let quoted = |text: &str| -> Vec<String> {
            text.split(['"', '\'', '`'])
                .filter(|word| word.starts_with("memory::"))
                .map(str::to_string)
                .collect()
        };
        let mut called = quoted(BUNDLE);
        for widget in serde_json::from_str::<Vec<Value>>(WIDGETS).unwrap() {
            called.extend(quoted(&widget.to_string()));
        }
        assert!(called.len() > 10, "{called:?}");
        for id in called {
            assert!(served.contains(&id.as_str()), "{id} is not served");
        }
    }
}
