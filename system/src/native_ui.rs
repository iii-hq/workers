//! The system worker's native app for the iii app: the System page and the
//! Machine widget (authoring SOP: workers/docs/sops/native-ui.md).
//!
//! Registers `system::native-ui`: internal, with the `native_ui` descriptor
//! in its metadata (title, icon, blurb, the bundle's path, sha256 and size,
//! and catalogue 3), serving `{path: "system/native.js"}`. The page shows
//! the host, a CPU and GPU chart with the 85 % line, tiles with sparklines
//! for memory, temperature, GPU, disk and network, and the volumes; a
//! window picker re-reads `system::history`, and `system::on-sample` keeps
//! it live.
//!
//! The bundle is compiled from `native-ui/` by `buildNativeUi` (TSX over the
//! `@iii-dev/native-ui` SDK) and embedded at compile time.
//!
//! The Machine widget's declaration (`native-ui/dist/native.widgets.json`,
//! written by the same build) goes in the descriptor's `widgets`, so the app
//! lists it on Home without running the bundle; the widget carries its own
//! catalogue (4) while `.catalog` stays the page's.

use std::sync::Arc;

use iii_native_ui::{NativeUi, NativeUiHandle};
use iii_sdk::IIIClient;

pub const BUNDLE_PATH: &str = "system/native.js";

/// `Chart`, `Stat` and `Meter` are catalogue 3: an older iii app shows
/// "Needs a newer iii app" instead of running it.
pub const CATALOG: u32 = 3;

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
    NativeUi::new("system")
        .app(
            "System",
            "cpu",
            "The machine the engine runs on: CPU, memory, temperature, GPU, disk and network.",
        )
        .bundle(BUNDLE_PATH, BUNDLE)
        .catalog(CATALOG)
        .widgets(WIDGETS)
}

/// Registers the System page. Call once, after the `system::*` functions;
/// keep the handle for the life of the worker.
pub fn register(iii: &Arc<IIIClient>) -> NativeUiHandle {
    native_ui().register(iii)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builder_accepts_the_app() {
        assert_eq!(native_ui().function_id(), "system::native-ui");
    }

    #[test]
    fn embedded_bundle_is_a_native_ui_app() {
        assert!(!BUNDLE.is_empty(), "native-ui/dist/native.js is empty");
        assert!(
            BUNDLE.contains("__vm_receive"),
            "built native.js looks wrong (no __vm_receive)"
        );
        assert!(BUNDLE.len() <= iii_native_ui::MAX_BUNDLE_BYTES);
        for needle in ["system::on-sample", "system::history", "system::snapshot"] {
            assert!(BUNDLE.contains(needle), "native.js must mention {needle}");
        }
    }

    #[test]
    fn descriptor_carries_the_app_the_bundle_hash_and_catalogue_3() {
        let meta = native_ui().metadata();
        assert_eq!(meta["internal"], true);
        let d = &meta["native_ui"];
        assert_eq!(d["v"], 1);
        assert_eq!(d["app"]["title"], "System");
        assert_eq!(d["app"]["icon"], "cpu");
        assert!(d["app"]["blurb"].as_str().is_some_and(|b| b.len() <= 120));
        assert_eq!(d["bundle"]["path"], BUNDLE_PATH);
        assert_eq!(d["bundle"]["hash"], iii_native_ui::sha256_hex(BUNDLE));
        assert_eq!(d["bundle"]["size"], BUNDLE.len());
        assert_eq!(d["catalog"], 3);
    }

    #[test]
    fn descriptor_lists_the_machine_widget_at_catalogue_4() {
        let meta = native_ui().metadata();
        let widgets = meta["native_ui"]["widgets"].as_array().expect("widgets");
        let ids: Vec<&str> = widgets.iter().filter_map(|w| w["id"].as_str()).collect();
        assert_eq!(
            ids.join(" "),
            "machine gpu temps traffic volumes health processes workers load host \
             cores power fans pressure battery ssd containers"
        );
        let machine = &widgets[0];
        assert_eq!(machine["id"], "machine");
        assert_eq!(machine["catalog"], 4);
        assert_eq!(machine["sizes"], serde_json::json!(["S", "M", "L", "XL"]));
        let volume = machine["params"]
            .as_array()
            .and_then(|p| p.iter().find(|p| p["key"] == "volume"))
            .expect("the volume parameter");
        assert_eq!(volume["fn"], "system::volumes");
    }
}
