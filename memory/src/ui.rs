//! Injectable console UI for the memory worker
//! (iii/tech-specs/2026-07-17-injectable-ui; authoring SOP:
//! workers/docs/sops/injectable-console-ui.md).
//!
//! Ships three assets into any running console:
//!
//! - `memory/page.js` (a `script` asset) — the palette and page registration.
//! - `memory/page-body.js` (a `module` asset) — loaded on first open. Banks in
//!   a left rail, the selected bank's memories (pin/edit/tombstone in place),
//!   a schematic graph, its always-injected markdown rules, and a turn-preview
//!   dry run. Everything re-reads live off `memory::on-item-changed` /
//!   `memory::on-bank-changed` through tab-scoped observers.
//! - `memory/styles.css` (a `style` asset) — the stylesheet, every rule
//!   scoped under `[data-iii-ui="memory"]`; the console mounts it as a
//!   `<link>` and link-swaps it on change, styles-before-scripts on boot.
//!
//! The registration machinery (content function `memory::ui-content`, one
//! `ade::ui::asset` observer per asset, `III_MEMORY_UI_WATCH` hot-reload
//! watcher) lives in the shared `iii-console-ui` crate (path-linked from
//! `workers/crates/console-ui`); this module only names the assets and embeds
//! their bytes.
//!
//! The assets are compiled from `ui/` by esbuild (react + @iii-dev/console-ui
//! external — they resolve through the console's import map at runtime) and
//! embedded at compile time so the worker stays one self-contained binary.
//! For the dev loop, set `III_MEMORY_UI_WATCH` to the build output directory
//! (or `1` for `ui/dist`): the worker polls all three files and observes a
//! changed asset afresh — every open console tab hot-swaps it.

use std::sync::Arc;

use iii_console_ui::ConsoleUi;
use iii_sdk::IIIClient;

pub const PAGE_PATH: &str = "memory/page.js";
pub const PAGE_BODY_PATH: &str = "memory/page-body.js";
pub const STYLES_PATH: &str = "memory/styles.css";

/// Built by `build.rs` (esbuild over `ui/`).
const PAGE_JS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/ui/dist/page.js"));
const PAGE_BODY_JS: &str =
    include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/ui/dist/page-body.js"));
const STYLES_CSS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/ui/dist/styles.css"));

fn console_ui() -> ConsoleUi {
    ConsoleUi::new("memory")
        .module(PAGE_BODY_PATH, PAGE_BODY_JS)
        .script(PAGE_PATH, PAGE_JS)
        .style(STYLES_PATH, STYLES_CSS)
}

/// Register the memory worker's console UI. Call after the `memory::*`
/// functions are registered.
pub fn register(iii: &Arc<IIIClient>) {
    console_ui().register(iii);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_builder_accepts_the_assets() {
        // The builder panics on any path/kind the ADE worker would reject.
        let _ = console_ui();
    }

    #[test]
    fn embedded_page_is_nonempty_esm() {
        assert!(PAGE_JS.contains("export"), "built page.js looks wrong");
    }

    #[test]
    fn page_loads_its_body_from_the_module_asset() {
        assert!(
            PAGE_BODY_JS.contains("export"),
            "built page-body.js looks wrong"
        );
        assert!(
            PAGE_JS.contains(PAGE_BODY_PATH),
            "page.js must load the page from {PAGE_BODY_PATH}"
        );
    }

    #[test]
    fn embedded_styles_are_scoped() {
        // esbuild prints the attribute selector unquoted ([data-iii-ui=memory]).
        assert!(
            STYLES_CSS.contains(r#"[data-iii-ui="memory"]"#)
                || STYLES_CSS.contains("[data-iii-ui=memory]"),
            "built styles.css must be scoped under the worker's data-iii-ui attribute"
        );
    }
}
