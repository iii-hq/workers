//! The sentinel worker's native UI for the iii app (the authoring SOP is
//! `docs/sops/native-ui.md`): what needs a person now, one problem with its
//! cause and what to do about it, an agent while it looks, the day in lanes
//! and a silence as a sentence, with eight widgets for Home.
//!
//! Registers `sentinel::native-ui`: internal, with the `native_ui` descriptor
//! in its metadata, serving `{path: "sentinel/native.js"}`. The bundle and the
//! widgets' declarations are built from `native-ui/` by `build.rs` and
//! embedded at compile time, as the console page in `ui.rs` is.
//!
//! The script has no timezone data: every local time it writes comes from the
//! `clock` of `sentinel::groups::activity`'s answer. It shows only what the
//! worker returns, which is redacted where it is captured.

use std::sync::Arc;

use iii_native_ui::{NativeUi, NativeUiHandle};
use iii_sdk::IIIClient;

pub const BUNDLE_PATH: &str = "sentinel/native.js";

/// `Diff` and the lanes' highlights are catalogue 6: an older iii app says it
/// needs a newer one.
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
    NativeUi::new("sentinel")
        .app(
            "Sentinel",
            "radar",
            "What broke, whether it needs you, why it happened and what to do about it.",
        )
        .bundle(BUNDLE_PATH, BUNDLE)
        .catalog(CATALOG)
        .widgets(WIDGETS)
}

/// Registers the UI. Call once, after the functions it calls; keep the handle
/// for the life of the worker.
pub fn register(iii: &Arc<IIIClient>) -> NativeUiHandle {
    native_ui().register(iii)
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;

    #[test]
    fn the_descriptor_carries_the_ui_and_its_widgets() {
        // The builder panics on anything the iii app would refuse.
        assert_eq!(native_ui().function_id(), "sentinel::native-ui");
        let meta = native_ui().metadata();
        assert_eq!(meta["internal"], true);
        let ui = &meta["native_ui"];
        assert_eq!(ui["app"]["title"], "Sentinel");
        assert_eq!(ui["bundle"]["path"], BUNDLE_PATH);
        assert_eq!(ui["bundle"]["hash"], iii_native_ui::sha256_hex(BUNDLE));
        assert_eq!(ui["catalog"], CATALOG);
        let widgets: Vec<_> = ui["widgets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|widget| widget["id"].as_str().unwrap())
            .collect();
        assert_eq!(
            widgets,
            [
                "need", "problem", "looking", "step", "hours", "silenced", "found", "today"
            ]
        );
    }

    /// A function renamed here and not there would be a page that never
    /// loads.
    #[test]
    fn the_ui_calls_functions_this_worker_has() {
        let mut served: Vec<String> = crate::functions::catalog()
            .iter()
            .map(|function| function.function_id.to_string())
            .collect();
        served.push(crate::events::ON_GROUP_CHANGED_FN.to_string());
        served.push(crate::events::ON_INVESTIGATION_CHANGED_FN.to_string());
        let quoted = |text: &str| -> Vec<String> {
            text.split(['"', '\'', '`'])
                .filter(|word| word.starts_with("sentinel::"))
                .map(str::to_string)
                .collect()
        };
        let mut called = quoted(BUNDLE);
        for widget in serde_json::from_str::<Vec<Value>>(WIDGETS).unwrap() {
            called.extend(quoted(&widget.to_string()));
        }
        assert!(called.len() > 10, "{called:?}");
        for id in called {
            assert!(served.contains(&id), "{id} is not served");
        }
    }
}
