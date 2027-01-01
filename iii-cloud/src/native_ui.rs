//! The iii-cloud worker's native app for the iii app (the authoring SOP is
//! `docs/sops/native-ui.md`): what needs the person across every project,
//! everybody's day on one clock, what version is where, and an environment at
//! the moment something happened, with nine widgets for Home.
//!
//! Registers `iii-cloud::native-ui`: internal, with the `native_ui` descriptor
//! in its metadata, serving `{path: "iii-cloud/native.js"}`. The bundle and
//! the widgets' declarations are built from `native-ui/` by `build.rs` and
//! embedded at compile time, as the console UI in `ui.rs` is.

use std::sync::Arc;

use iii_native_ui::{NativeUi, NativeUiHandle};
use iii_sdk::IIIClient;

pub const BUNDLE_PATH: &str = "iii-cloud/native.js";

/// `Chart.zeros` and the hold of a `Button` are catalogue 6: an older iii app
/// says it needs a newer one.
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
    NativeUi::new("iii-cloud")
        .app(
            "iii cloud",
            "cloud",
            "What needs you across every project, and what happened when.",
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
    use sha2::{Digest, Sha256};

    use super::*;
    use crate::functions::catalog;

    /// Private functions the app observes: nobody calls them.
    const OBSERVED: [&str; 2] = ["iii-cloud::on-change", "iii-cloud::on-stream"];

    #[test]
    fn the_descriptor_carries_the_app_and_its_widgets() {
        // The builder panics on anything the iii app would refuse.
        assert_eq!(native_ui().function_id(), "iii-cloud::native-ui");
        let meta = native_ui().metadata();
        assert_eq!(meta["internal"], true);
        let app = &meta["native_ui"];
        assert_eq!(app["app"]["title"], "iii cloud");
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
                "needs", "serving", "day", "everyone", "speed", "memory", "week", "repeats",
                "queue"
            ]
        );
    }

    /// Its letters are written as themselves (`shortChildren`): what the
    /// worker carries is the file, byte for byte, and its version is of those.
    #[test]
    fn the_bundle_is_the_file_byte_for_byte() {
        let file = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/native-ui/dist/native.js"
        ))
        .unwrap();
        assert!(BUNDLE.as_bytes() == file, "not the file that was built");
        assert!(BUNDLE.contains('’') && BUNDLE.len() > BUNDLE.chars().count());
        let of_the_file: String = Sha256::digest(&file)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let meta = native_ui().metadata();
        assert_eq!(meta["native_ui"]["bundle"]["hash"], of_the_file);
    }

    /// A function renamed here and not there would be a page that never
    /// loads.
    #[test]
    fn the_app_calls_functions_this_worker_has() {
        let served: Vec<_> = catalog()
            .iter()
            .map(|function| function.function_id)
            .collect();
        let quoted = |text: &str| -> Vec<String> {
            text.split(['"', '\'', '`'])
                .filter(|word| word.starts_with("iii-cloud::"))
                .map(str::to_owned)
                .collect()
        };
        let mut called = quoted(BUNDLE);
        // What a widget's form asks for its choices is in its declaration.
        let options = quoted(WIDGETS);
        assert!(!options.is_empty());
        called.extend(options);
        assert!(called.len() > 8, "{called:?}");
        for id in called {
            assert!(
                served.contains(&id.as_str()) || OBSERVED.contains(&id.as_str()),
                "{id} is not served"
            );
        }
    }
}
