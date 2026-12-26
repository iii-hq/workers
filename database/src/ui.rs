//! Injectable console UI for the database worker
//! (iii/tech-specs/2026-07-17-injectable-ui; authoring SOP:
//! workers/docs/sops/injectable-console-ui.md).
//!
//! Ships three assets into any running console:
//!
//! - `database/page.js` (a `script` asset) — a function-call renderer for
//!   every `database::*` call (SQL with highlighting, request chips, result
//!   tables, batch/transaction step lists; errors fall through to the
//!   console's built-in error card), the settings form, the palette rows and
//!   the `database` page's registration.
//! - `database/page-body.js` (a `module` asset) — that page itself: schema
//!   tree, paged row grid, row inspector, SQL panel (reads via
//!   `database::query`, writes via `database::execute`). page.js loads it when
//!   the page first opens.
//! - `database/styles.css` (a `style` asset) — the stylesheet for all of it, every
//!   rule scoped under `[data-iii-ui="database"]`; the console mounts it as a
//!   `<link>` and link-swaps it on change, styles-before-scripts on boot.
//!
//! The registration machinery (content function `database::ui-content`, one
//! observer of `ade::ui::asset` per asset, `III_DATABASE_UI_WATCH`
//! hot-reload watcher) lives in the shared `iii-console-ui` crate (path-linked from
//! `workers/crates/console-ui`); this module only names the assets and
//! embeds their bytes.
//!
//! The assets are compiled from `ui/` by esbuild (react + @iii-dev/console-ui
//! external — they resolve through the console's import map at runtime) and
//! embedded at compile time so the worker stays one self-contained binary.
//! For the dev loop, set `III_DATABASE_UI_WATCH` to the build output
//! directory (or `1` for `ui/dist`): the worker polls all three files and
//! observes a changed asset afresh — every open console tab hot-swaps it.

use std::sync::Arc;

use iii_console_ui::ConsoleUi;
use iii_sdk::IIIClient;

pub const PAGE_PATH: &str = "database/page.js";
pub const PAGE_BODY_PATH: &str = "database/page-body.js";
pub const STYLES_PATH: &str = "database/styles.css";

/// Built by `build.rs` (esbuild over `ui/`).
const PAGE_JS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/ui/dist/page.js"));
const PAGE_BODY_JS: &str =
    include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/ui/dist/page-body.js"));
const STYLES_CSS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/ui/dist/styles.css"));

fn console_ui() -> ConsoleUi {
    ConsoleUi::new("database")
        .module(PAGE_BODY_PATH, PAGE_BODY_JS)
        .script(PAGE_PATH, PAGE_JS)
        .style(STYLES_PATH, STYLES_CSS)
}

/// Register the database worker's console UI. Call after all
/// `database::*` functions are registered.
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

    /// The build keeps the body out of page.js (`pageModules` in
    /// ui/build.mjs); a path that names no served asset would only fail once
    /// somebody opens the page.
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
    fn embedded_page_registers_the_config_form() {
        // The configuration form ships inside page.js; a build that loses it
        // leaves database without its editable interface in global Settings.
        assert!(
            PAGE_JS.contains("configForms"),
            "built page.js no longer registers the configuration form"
        );
    }

    #[test]
    fn embedded_styles_are_scoped() {
        // esbuild prints the attribute selector unquoted ([data-iii-ui=database]).
        assert!(
            STYLES_CSS.contains(r#"[data-iii-ui="database"]"#)
                || STYLES_CSS.contains("[data-iii-ui=database]"),
            "built styles.css must be scoped under the worker's data-iii-ui attribute"
        );
    }
}
