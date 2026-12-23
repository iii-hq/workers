//! The iii-cloud worker's native app for the iii app (the authoring SOP is
//! `docs/sops/native-ui.md`): what needs the person across every project,
//! everybody's day on one clock, what version is where, and an environment at
//! the moment something happened.
//!
//! Registers `iii-cloud::native-ui`: internal, with the `native_ui` descriptor
//! in its metadata, serving `{path: "iii-cloud/native.js"}`. The bundle is
//! built from `native-ui/` by `build.rs` and embedded at compile time, as the
//! console UI in `ui.rs` is.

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

fn native_ui() -> NativeUi {
    NativeUi::new("iii-cloud")
        .app(
            "iii cloud",
            "cloud",
            "What needs you across every project, and what happened when.",
        )
        .bundle(BUNDLE_PATH, BUNDLE)
        .catalog(CATALOG)
}

/// Registers the app. Call once, after the functions it calls; keep the
/// handle for the life of the worker.
pub fn register(iii: &Arc<IIIClient>) -> NativeUiHandle {
    native_ui().register(iii)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::functions::catalog;

    /// What the app calls and hides when it isn't there: the functions another
    /// branch adds to this worker. Each leaves this list when it is served.
    const NOT_YET: [&str; 3] = [
        "iii-cloud::handoffs",
        "iii-cloud::clone",
        "iii-cloud::logs::said",
    ];
    /// Private functions the app observes: nobody calls them.
    const OBSERVED: [&str; 2] = ["iii-cloud::on-change", "iii-cloud::on-stream"];

    #[test]
    fn the_descriptor_carries_the_app() {
        // The builder panics on anything the iii app would refuse.
        assert_eq!(native_ui().function_id(), "iii-cloud::native-ui");
        let meta = native_ui().metadata();
        assert_eq!(meta["internal"], true);
        let app = &meta["native_ui"];
        assert_eq!(app["app"]["title"], "iii cloud");
        assert_eq!(app["bundle"]["path"], BUNDLE_PATH);
        assert_eq!(app["bundle"]["hash"], iii_native_ui::sha256_hex(BUNDLE));
        assert_eq!(app["catalog"], CATALOG);
    }

    /// A function renamed here and not there would be a page that never
    /// loads.
    #[test]
    fn the_app_calls_functions_this_worker_has() {
        let served: Vec<_> = catalog()
            .iter()
            .map(|function| function.function_id)
            .collect();
        let called: Vec<_> = BUNDLE
            .split(['"', '\'', '`'])
            .filter(|word| word.starts_with("iii-cloud::"))
            .collect();
        assert!(called.len() > 8, "{called:?}");
        for id in called {
            assert!(
                served.contains(&id) || NOT_YET.contains(&id) || OBSERVED.contains(&id),
                "{id} is not served"
            );
        }
    }
}
