//! The github worker's native UI for the iii app (the authoring SOP is
//! `docs/sops/native-ui.md`): what waits for the person in each repository,
//! one at a time, a repository, a pull request with its artifacts, checks and
//! files, and an issue, with widgets for Home; and what the Chat shows where
//! an agent opened or merged a pull request.
//!
//! Registers `github::native-ui`: internal, with the `native_ui` descriptor
//! in its metadata, serving `{path: "github/native.js"}`. The bundle and its
//! declarations are built from `native-ui/` by `build.rs` and embedded at
//! compile time, as the console UI in `ui.rs` is.
//!
//! The screens read with [`crate::reads`] and write with the typed functions
//! an agent has; they never see the token, and pictures and videos reach them
//! through `github::pr::artifact-media`.

use std::sync::Arc;

use iii_native_ui::{NativeUi, NativeUiHandle};
use iii_sdk::IIIClient;

pub const BUNDLE_PATH: &str = "github/native.js";

/// Files of the worker in `Image`, `Video`, `HtmlView` and `Markdown`, the
/// Chat and page shortcuts are catalogue 6: an older iii app says it needs a
/// newer one.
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

/// The message's declaration, from the same build.
const MESSAGES: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/native-ui/dist/native.messages.json"
));

fn native_ui() -> NativeUi {
    NativeUi::new("github")
        .app(
            "GitHub",
            "git-pull-request",
            "What waits for you, and what an agent built, to read and to answer.",
        )
        .bundle(BUNDLE_PATH, BUNDLE)
        .catalog(CATALOG)
        .widgets(WIDGETS)
        .messages(MESSAGES)
}

/// Registers the native UI. Call once, after the functions it calls; keep the
/// handle for the life of the worker.
pub fn register(iii: &Arc<IIIClient>) -> NativeUiHandle {
    native_ui().register(iii)
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;

    #[test]
    fn the_descriptor_carries_the_screens_and_the_widgets() {
        // The builder panics on anything the iii app would refuse.
        assert_eq!(native_ui().function_id(), "github::native-ui");
        let meta = native_ui().metadata();
        assert_eq!(meta["internal"], true);
        let app = &meta["native_ui"];
        assert_eq!(app["app"]["title"], "GitHub");
        assert_eq!(app["bundle"]["path"], BUNDLE_PATH);
        assert_eq!(app["bundle"]["hash"], iii_native_ui::sha256_hex(BUNDLE));
        assert_eq!(app["catalog"], CATALOG);
        // An older iii app shows the screens, and the rows of the calls where
        // the message would be.
        let messages = app["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0]["id"], "pull");
        assert_eq!(messages[0]["catalog"], 10);
    }

    /// A function renamed here and not there would be a page that never
    /// loads.
    #[test]
    fn the_screens_call_functions_this_worker_has() {
        let mut served: Vec<_> = crate::functions::catalog()
            .iter()
            .map(|function| function.function_id)
            .collect();
        served.push(crate::events::ON_CALLED_FN);
        let quoted = |text: &str| -> Vec<String> {
            text.split(['"', '\'', '`'])
                .filter(|word| word.starts_with("github::"))
                .map(str::to_string)
                .collect()
        };
        let mut called = quoted(BUNDLE);
        for widget in serde_json::from_str::<Vec<Value>>(WIDGETS).unwrap() {
            called.extend(quoted(&widget.to_string()));
        }
        called.extend(quoted(MESSAGES));
        assert!(called.len() > 20, "{called:?}");
        for id in called {
            assert!(served.contains(&id.as_str()), "{id} is not served");
        }
    }
}
