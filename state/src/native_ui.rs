//! The state worker's native app for the iii app: the State page, its live
//! feed, a scope as a table, one value edited by its types, and the Home
//! widgets (authoring SOP: workers/docs/sops/native-ui.md).
//!
//! Registers `state::native-ui`: internal, with the `native_ui` descriptor
//! in its metadata (title, icon, blurb, the bundle's path, sha256 and size,
//! catalogue 5 and the widgets), serving `{path: "state/native.js"}`. The
//! app calls only this worker's public functions: it reads with
//! `state::scopes`, `state::entries`, `state::list_keys` and
//! `state::watchers`, writes with
//! `state::update`, `state::compare-and-set` (a new key) and
//! `state::delete`, and observes `state::on-changed` while a page is open.
//! The scope parameter of its widgets is `state::scope-options`.
//!
//! The bundle and the widget declarations are compiled from `native-ui/` by
//! `buildNativeUi` (TSX over the `@iii-dev/native-ui` SDK) and embedded at
//! compile time. For the dev loop, set `III_STATE_NATIVE_UI_WATCH` to the
//! build output directory (or `1` for `native-ui/dist`): an open page of the
//! app reloads with each build.

use std::sync::Arc;

use iii_native_ui::{NativeUi, NativeUiHandle};
use iii_sdk::IIIClient;

pub const BUNDLE_PATH: &str = "state/native.js";

/// `ValueView`, `Diff`, `DataGrid` and `Slider` are catalogue 5: an older iii
/// app shows "Needs a newer iii app" instead of running it.
pub const CATALOG: u32 = 5;

/// Built by `build.rs` (`buildNativeUi` over `native-ui/`).
const BUNDLE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/native-ui/dist/native.js"
));

/// The widget declarations the same build writes next to the bundle.
const WIDGETS: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/native-ui/dist/native.widgets.json"
));

pub fn native_ui() -> NativeUi {
    NativeUi::new("state")
        .app(
            "State",
            "database",
            "The state workers share: pin a flag or a counter, watch it change live, edit any value.",
        )
        .bundle(BUNDLE_PATH, BUNDLE)
        .catalog(CATALOG)
        .widgets(WIDGETS)
}

/// Registers the app. Call once, after `functions::register_functions`.
/// Dropping the handle does not unregister it.
pub fn register(iii: &Arc<IIIClient>) -> NativeUiHandle {
    native_ui().register(iii)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builder_accepts_the_app() {
        assert_eq!(native_ui().function_id(), "state::native-ui");
    }

    #[test]
    fn embedded_bundle_is_a_native_ui_app() {
        assert!(
            BUNDLE.contains("__vm_receive"),
            "built native.js looks wrong (no __vm_receive)"
        );
        assert!(BUNDLE.len() <= iii_native_ui::MAX_BUNDLE_BYTES);
        for needle in [
            "state::scopes",
            "state::entries",
            "state::list_keys",
            "state::watchers",
            "state::update",
            "state::compare-and-set",
            "state::delete",
            "state::on-changed",
        ] {
            assert!(BUNDLE.contains(needle), "native.js must mention {needle}");
        }
    }

    #[test]
    fn descriptor_carries_the_app_and_the_bundle_hash() {
        let meta = native_ui().metadata();
        assert_eq!(meta["internal"], true);
        let d = &meta["native_ui"];
        assert_eq!(d["v"], 1);
        assert_eq!(d["app"]["title"], "State");
        assert_eq!(d["app"]["icon"], "database");
        assert!(d["app"]["blurb"].as_str().is_some_and(|b| b.len() <= 120));
        assert_eq!(d["bundle"]["path"], BUNDLE_PATH);
        assert_eq!(d["bundle"]["hash"], iii_native_ui::sha256_hex(BUNDLE));
        assert_eq!(d["bundle"]["size"], BUNDLE.len());
        assert_eq!(d["catalog"], CATALOG);
    }

    #[test]
    fn descriptor_lists_the_widgets_and_where_their_scopes_come_from() {
        let meta = native_ui().metadata();
        let widgets = meta["native_ui"]["widgets"].as_array().expect("widgets");
        let ids: Vec<&str> = widgets.iter().filter_map(|w| w["id"].as_str()).collect();
        assert_eq!(ids, ["pin", "flags", "live", "breakdown"]);
        for id in ["live", "breakdown"] {
            let scope = widgets
                .iter()
                .find(|w| w["id"] == id)
                .and_then(|w| w["params"].as_array())
                .and_then(|params| params.iter().find(|p| p["key"] == "scope"))
                .unwrap_or_else(|| panic!("{id} has a scope parameter"));
            assert_eq!(scope["fn"], crate::functions::SCOPE_OPTIONS_FN);
        }
    }
}
