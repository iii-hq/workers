//! Injectable console UI for the shell worker
//! (iii/tech-specs/2026-07-17-injectable-ui; authoring SOP:
//! workers/docs/sops/injectable-console-ui.md).
//!
//! Ships four assets into any running console:
//!
//! - `ide/page.js` (kind `script`) — page registration, chat cards and
//!   composer controls, commands and palette rows.
//! - `ide/page-body.js` (kind `module`) — the IDE when first opened.
//! - `ide/styles.css` (kind `style`) — the stylesheet, every rule
//!   scoped under `[data-iii-ui="ide"]`.
//! - `ide/xterm.js` (kind `module`) — the xterm terminal emulator, which
//!   the body imports only when a terminal opens.
//!
//! Register modules before their callers, also for replay on reconnect.
//!
//! The registration machinery (content function `ide::ui-content`, one
//! `ade::ui::asset` observer per asset with args `{ kind, path }`,
//! `III_IDE_UI_WATCH` hot-reload watcher) lives in the shared
//! `iii-console-ui` crate (path-linked from `workers/crates/console-ui`);
//! this module only names the assets and embeds their bytes. The page's
//! per-pane state (browsed folder, open tabs, terminal layout) is served by
//! `ui_state.rs` from the worker's data directory, never a configuration
//! entry; the legacy `shell-ui` entry is imported once at boot.
//!
//! The assets are compiled from `ui/` by esbuild (react +
//! @iii-dev/console-ui external — they resolve through the console's
//! import map at runtime) and embedded at compile time so the worker
//! stays one self-contained binary. For the dev loop, set
//! `III_IDE_UI_WATCH` to the build output directory (or `1` for
//! `ui/dist`): the worker polls every built asset and observes a changed
//! asset afresh — every open console tab hot-swaps it (xterm.js alone
//! reaches a tab's terminals once page.js reloads: the body keeps the module
//! it imported).

use iii_console_ui::ConsoleUi;
use iii_sdk::IIIClient;

pub const PAGE_PATH: &str = "ide/page.js";
pub const PAGE_BODY_PATH: &str = "ide/page-body.js";
pub const STYLES_PATH: &str = "ide/styles.css";
pub const XTERM_PATH: &str = "ide/xterm.js";

/// Built by `build.rs` (esbuild over `ui/`).
const PAGE_JS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/ui/dist/page.js"));
const PAGE_BODY_JS: &str =
    include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/ui/dist/page-body.js"));
const STYLES_CSS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/ui/dist/styles.css"));
const XTERM_JS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/ui/dist/xterm.js"));

fn console_ui() -> ConsoleUi {
    ConsoleUi::new("ide")
        .module(XTERM_PATH, XTERM_JS)
        .module(PAGE_BODY_PATH, PAGE_BODY_JS)
        .script(PAGE_PATH, PAGE_JS)
        .style(STYLES_PATH, STYLES_CSS)
}

/// Register the shell worker's console UI. Call after the function
/// surface is registered.
///
/// The `iii-console-ui` crate wants an `Arc<IIIClient>` (its watcher task
/// clones it); shell passes the client handle around by value everywhere
/// (`IIIClient` is `Clone` — a cheap handle over the shared connection),
/// so the Arc is built here rather than rippling through main.
pub fn register(iii: &IIIClient) {
    console_ui().register(&std::sync::Arc::new(iii.clone()));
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
        assert!(PAGE_BODY_JS.contains("export"));
        assert!(PAGE_JS.contains(PAGE_BODY_PATH));
        assert!(!PAGE_JS.contains(XTERM_PATH));
    }

    #[test]
    fn embedded_styles_are_scoped() {
        // esbuild prints the attribute selector unquoted
        // ([data-iii-ui=ide]).
        assert!(
            STYLES_CSS.contains(r#"[data-iii-ui="ide"]"#)
                || STYLES_CSS.contains("[data-iii-ui=ide]"),
            "built styles.css must be scoped under the worker's data-iii-ui attribute"
        );
    }

    /// The textarea class xterm creates for keyboard input: survives
    /// minification and appears nowhere else in the bundle.
    const XTERM_MARKER: &str = "xterm-helper-textarea";

    #[test]
    fn xterm_ships_as_its_own_module_under_the_console_cap() {
        assert!(
            XTERM_JS.contains(XTERM_MARKER),
            "built xterm.js looks wrong"
        );
        assert!(
            XTERM_JS.len() < 8 * 1024 * 1024,
            "{XTERM_PATH} is {} bytes — past the console's 8 MiB asset cap",
            XTERM_JS.len()
        );
    }

    /// xterm is loaded on demand; a value import of `@xterm/*` anywhere in
    /// either bundle would load it before a terminal opens.
    #[test]
    fn page_does_not_bundle_xterm() {
        assert!(
            !PAGE_JS.contains(XTERM_MARKER) && !PAGE_BODY_JS.contains(XTERM_MARKER),
            "IDE bundles xterm — import it only through host.importModule"
        );
        assert!(
            PAGE_BODY_JS.contains(XTERM_PATH),
            "page-body.js must import xterm from {XTERM_PATH}"
        );
    }
}
