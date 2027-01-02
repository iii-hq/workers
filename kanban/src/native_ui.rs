//! Native app of the kanban worker for the iii app
//! (ide/projects/kanban-native-ui/design.md; authoring SOP:
//! workers/docs/sops/native-ui.md).
//!
//! Registers `kanban::native-ui`: internal, with the `native_ui` descriptor in
//! its metadata (title, icon, blurb, the bundle's path, sha256 and size, and
//! catalogue 8), and serving `{path: "kanban/native.js"}` → `{content, hash,
//! size}`. The iii app finds it on its probe, fetches the bundle, checks the
//! hash and runs it in a QuickJS VM: the pulse of every project and of one
//! (what waits, how far each is and when it lands), the board (one column per
//! page on a phone, side by side on a wide screen) and the list, the questions
//! agents ask answered in place, a ticket with its conversation, new tickets
//! and projects, filters, and the releases to read; six widgets for Home; and
//! the project of a conversation, for its Context; and what the Chat shows where
//! a ticket was made or moved.
//!
//! The bundle and its declarations are compiled from `native-ui/` by
//! `buildNativeUi` (TSX over the `@iii-dev/native-ui` SDK) and embedded at
//! compile time, like the console UI in `ui.rs`. The registration machinery (descriptor, content handler,
//! `III_KANBAN_NATIVE_UI_WATCH` hot reload) lives in the shared
//! `iii-native-ui` crate (path-linked from `workers/crates/native-ui`).

use std::sync::Arc;

use iii_native_ui::{NativeUi, NativeUiHandle};
use iii_sdk::IIIClient;

pub const BUNDLE_PATH: &str = "kanban/native.js";

/// The catalogue the bundle needs: the pulse is made of catalogue 8's tiles,
/// rings, blocks and charts. An older iii app shows "Needs a newer iii app"
/// instead of running it.
pub const CATALOG: u32 = 8;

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

pub fn native_ui() -> NativeUi {
    NativeUi::new("kanban")
        .app(
            "Kanban",
            "columns-2",
            "What waits for you, how far each project is and when it lands, the board and the list.",
        )
        .bundle(BUNDLE_PATH, BUNDLE)
        .catalog(CATALOG)
        .widgets(WIDGETS)
        .messages(MESSAGES)
}

/// Register the kanban worker's native app. Call once, after the `kanban::*`
/// functions are registered; keep the handle for the life of the worker (the
/// dev watcher replaces the registration through it).
pub fn register(iii: &Arc<IIIClient>) -> NativeUiHandle {
    native_ui().register(iii)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builder_accepts_the_app() {
        // The builder panics on anything the iii app would refuse (title,
        // icon, blurb, path, size).
        assert_eq!(native_ui().function_id(), "kanban::native-ui");
    }

    #[test]
    fn embedded_bundle_is_a_native_ui_app() {
        assert!(!BUNDLE.is_empty(), "native-ui/dist/native.js is empty");
        // One IIFE with the SDK runtime: it defines __vm_receive for the host.
        assert!(
            BUNDLE.contains("__vm_receive"),
            "built native.js looks wrong (no __vm_receive)"
        );
        assert!(
            BUNDLE.len() <= iii_native_ui::MAX_BUNDLE_BYTES,
            "native.js is above the app's 1 MiB limit"
        );
        // The app's own calls and the function it observes are compiled in.
        for needle in [
            "kanban::on-change",
            "overview::get",
            "board::get",
            "ticket::move",
            "question::list",
            "question::answer",
        ] {
            assert!(BUNDLE.contains(needle), "native.js must mention {needle}");
        }
    }

    #[test]
    fn descriptor_carries_the_app_the_bundle_hash_and_catalogue_8() {
        let meta = native_ui().metadata();
        assert_eq!(meta["internal"], true);
        let d = &meta["native_ui"];
        assert_eq!(d["v"], 1);
        assert_eq!(d["app"]["title"], "Kanban");
        assert_eq!(d["app"]["icon"], "columns-2");
        assert!(d["app"]["blurb"].as_str().is_some_and(|b| b.len() <= 120));
        assert_eq!(d["bundle"]["path"], BUNDLE_PATH);
        assert_eq!(d["bundle"]["hash"], iii_native_ui::sha256_hex(BUNDLE));
        assert_eq!(d["bundle"]["size"], BUNDLE.len());
        assert_eq!(d["catalog"], 8);
        assert_eq!(d["dev"], false);
    }

    /// The pages keep to catalogue 8: an older iii app shows them, and the
    /// rows of the calls where the message would be.
    #[test]
    fn descriptor_carries_the_message_of_a_ticket_made_or_moved() {
        let meta = native_ui().metadata();
        let [message] = meta["native_ui"]["messages"].as_array().unwrap().as_slice() else {
            panic!("one message");
        };
        assert_eq!(message["id"], "ticket");
        assert_eq!(message["catalog"], 10);
        let functions = include_str!("functions.rs");
        for list in ["of", "reads"] {
            for id in message[list].as_array().unwrap() {
                let id = id.as_str().unwrap();
                let own = id.strip_prefix("kanban::").unwrap();
                assert!(
                    functions.contains(&format!("\"{id}\""))
                        || functions.contains(&format!("\"{own}\"")),
                    "{id} isn't registered"
                );
            }
        }
    }

    #[test]
    fn descriptor_carries_the_widgets_and_the_functions_their_forms_ask() {
        let meta = native_ui().metadata();
        let widgets = meta["native_ui"]["widgets"].as_array().unwrap();
        let ids: Vec<_> = widgets.iter().map(|w| w["id"].as_str().unwrap()).collect();
        assert_eq!(
            ids,
            [
                "waits",
                "far",
                "lands",
                "milestone",
                "done",
                "working",
                "project"
            ]
        );
        for widget in &widgets[..6] {
            assert!(!widget["blurb"].as_str().unwrap().is_empty());
            for param in widget["params"].as_array().unwrap() {
                let asked = param["fn"].as_str().unwrap();
                assert!(
                    [crate::choices::PROJECTS_FN, crate::choices::MILESTONES_FN].contains(&asked),
                    "{asked} is not served"
                );
                assert_eq!(param["default"], crate::choices::ANY);
            }
        }
        // The one of the Context, which an app of an older catalogue leaves out.
        let (project, context) = (&widgets[6], &widgets[6]["context"]);
        assert_eq!(project["places"], serde_json::json!(["context"]));
        assert_eq!(project["catalog"], 10);
        assert!(project.get("sizes").is_none());
        assert_eq!(context["of"], crate::session_project::PROJECT_FN);
        assert_eq!(context["on"], crate::session_project::ON_PROJECT_CHANGED_FN);
        assert_eq!(context["pip"], true);
    }
}
