//! Injectable console UI for the canvas worker.
//!
//! Ships four assets into any running console:
//!
//! - `canvas/page.js` (a `script` asset) — the canvas page (list, edit, draw)
//!   plus the chat renderer for `canvas::*` calls.
//! - `canvas/styles.css` (a `style` asset) — the stylesheet, every rule scoped
//!   under `[data-iii-ui="canvas"]`.
//! - `canvas/mermaid.js` (a `script` asset) — the bundled mermaid renderer,
//!   lazily `import()`ed by page.js via `ui/src/lib/loaders.ts`.
//! - `canvas/freeform.js` (a `script` asset) — the bundled excalidraw
//!   whiteboard + mermaid→excalidraw converter, same lazy-load path.
//!
//! The vendor bundles are `.js`, not `.mjs`: the console only accepts script
//! paths ending in `.js` (the `iii-console-ui` builder panics on anything
//! else). And because the console eagerly `import()`s every `script` asset
//! and calls its default export as `setup(host)`, both vendor entries
//! default-export a no-op setup and carry their real payload as named exports
//! (see `ui/mermaid-entry.ts` / `ui/freeform-entry.ts`).
//!
//! The whiteboard's fonts are binary, which an asset can't be: they are plain
//! files, `ui/dist/files`, that `canvas::ui-file` hands to the ADE for its
//! `GET /ui-files/canvas/…` route.
//!
//! The registration machinery (content function `canvas::ui-content`, one
//! `ade::ui::asset` observer per asset, the `III_CANVAS_UI_WATCH`
//! hot-reload watcher) lives in the shared `iii-console-ui` crate; this module only names
//! the assets and embeds their bytes.
//!
//! The assets are compiled from `ui/` by esbuild (react and
//! `@iii-dev/console-ui` external for page.js, so they resolve through the
//! console's import map at runtime) and embedded at compile time, so the
//! worker stays one self-contained binary.

use std::sync::Arc;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use iii_console_ui::ConsoleUi;
use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use include_dir::{Dir, include_dir};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const PAGE_PATH: &str = "canvas/page.js";
pub const STYLES_PATH: &str = "canvas/styles.css";
pub const MERMAID_PATH: &str = "canvas/mermaid.js";
pub const FREEFORM_PATH: &str = "canvas/freeform.js";
pub const UI_FILE_FN_ID: &str = "canvas::ui-file";

/// Built by `build.rs` (esbuild over `ui/`).
const PAGE_JS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/ui/dist/page.js"));
const STYLES_CSS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/ui/dist/styles.css"));
const MERMAID_JS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/ui/dist/mermaid.js"));
const FREEFORM_JS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/ui/dist/freeform.js"));
/// `excalidraw-<version>/fonts/<family>/<name>.woff2`.
static FILES: Dir<'_> = include_dir!("$CARGO_MANIFEST_DIR/ui/dist/files");

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UiFileInput {
    /// The file's path under `/ui-files/canvas/`.
    pub path: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct UiFileOutput {
    pub content_base64: String,
    pub content_type: String,
    /// `immutable`: the version is in the path.
    pub cache: String,
}

fn ui_file(path: &str) -> Result<UiFileOutput, Error> {
    let file = FILES
        .get_file(path)
        .ok_or_else(|| Error::Handler(format!("no such file: {path}")))?;
    Ok(UiFileOutput {
        content_base64: STANDARD.encode(file.contents()),
        content_type: "font/woff2".to_string(),
        cache: "immutable".to_string(),
    })
}

fn console_ui() -> ConsoleUi {
    ConsoleUi::new("canvas")
        .script(PAGE_PATH, PAGE_JS)
        .style(STYLES_PATH, STYLES_CSS)
        .script(MERMAID_PATH, MERMAID_JS)
        .script(FREEFORM_PATH, FREEFORM_JS)
}

/// Register the canvas worker's console UI. Call after the functions it
/// drives.
pub fn register(iii: &Arc<IIIClient>) {
    iii.register_function(
        UI_FILE_FN_ID,
        RegisterFunction::new_async(|input: UiFileInput| async move { ui_file(&input.path) })
            .description("Internal: serves a whiteboard font to the console's /ui-files route."),
    );
    console_ui().register(iii);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The console's hard cap on one injected asset.
    const ASSET_CAP_BYTES: usize = 8 * 1024 * 1024;

    #[test]
    fn ui_builder_accepts_the_assets() {
        // The builder panics on any path or kind the ADE worker would reject.
        let _ = console_ui();
    }

    #[test]
    fn embedded_page_is_nonempty_esm() {
        assert!(PAGE_JS.contains("export"), "built page.js looks wrong");
    }

    /// An unscoped rule in injected CSS is unlayered and silently beats the
    /// console's own styles document-wide.
    #[test]
    fn embedded_styles_are_scoped() {
        // esbuild prints the attribute selector unquoted ([data-iii-ui=canvas]).
        assert!(
            STYLES_CSS.contains(r#"[data-iii-ui="canvas"]"#)
                || STYLES_CSS.contains("[data-iii-ui=canvas]"),
            "built styles.css must be scoped under the worker's data-iii-ui attribute"
        );
    }

    /// The console eagerly imports every `script` asset and calls its
    /// default export as `setup(host)`; a vendor bundle without one logs a
    /// loader error in every tab.
    #[test]
    fn embedded_vendor_bundles_are_esm_with_a_default_export() {
        for (path, content) in [(MERMAID_PATH, MERMAID_JS), (FREEFORM_PATH, FREEFORM_JS)] {
            assert!(content.contains("export"), "built {path} looks wrong");
            assert!(
                content.contains("default"),
                "built {path} must default-export a no-op setup for the console loader"
            );
        }
    }

    /// A font the whiteboard names and the worker doesn't carry would be the
    /// system's, with nobody told.
    #[test]
    fn every_font_the_whiteboard_names_is_served() {
        let version = FILES.dirs().next().expect("one version").path().display();
        let mut fonts = 0;
        for (end, _) in FREEFORM_JS.match_indices(".woff2\"") {
            let (_, name) = FREEFORM_JS[..end].rsplit_once("fonts/").unwrap();
            let file = ui_file(&format!("{version}/fonts/{name}.woff2")).unwrap();
            let bytes = STANDARD.decode(file.content_base64).unwrap();
            assert!(bytes.starts_with(b"wOF2"), "{name} is not a font");
            fonts += 1;
        }
        assert!(fonts > 20, "only {fonts} fonts");
        assert!(ui_file("excalidraw-0/fonts/Virgil/Virgil-Regular.woff2").is_err());
        assert!(ui_file("../src/ui.rs").is_err());
    }

    /// The ADE worker rejects any asset over 8 MiB; the vendor bundles are the
    /// ones that can silently grow past it on a dependency bump.
    #[test]
    fn every_embedded_asset_stays_under_the_console_cap() {
        for (path, content) in [
            (PAGE_PATH, PAGE_JS),
            (STYLES_PATH, STYLES_CSS),
            (MERMAID_PATH, MERMAID_JS),
            (FREEFORM_PATH, FREEFORM_JS),
        ] {
            assert!(
                content.len() < ASSET_CAP_BYTES,
                "{path} is {} bytes — past the console's {ASSET_CAP_BYTES}-byte cap",
                content.len()
            );
        }
    }
}
