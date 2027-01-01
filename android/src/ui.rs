//! Injectable console UI (authoring contract: `ade/skills/injectable-ui.md`).
//!
//! - `android/page.js` (a `script` asset of `ade::ui::asset`): the page and
//!   live preview shared with `ios-simulator` (`packages/device-ui`), which stay
//!   away where that worker already shows Android's devices, and the chat card
//!   for this worker's screenshots.
//! - `android/styles.css` (a `style` asset): every rule scoped under
//!   `[data-iii-ui="android"]`.
//!
//! Built from `ui/` by `build.rs` and embedded, so the worker stays one
//! binary. `III_ANDROID_UI_WATCH=1` hot-reloads `ui/dist` in development.

use std::sync::Arc;

use iii_console_ui::ConsoleUi;
use iii_sdk::IIIClient;

pub const PAGE_PATH: &str = "android/page.js";
pub const STYLES_PATH: &str = "android/styles.css";

const PAGE_JS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/ui/dist/page.js"));
const STYLES_CSS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/ui/dist/styles.css"));

fn console_ui() -> ConsoleUi {
    ConsoleUi::new("android")
        .script(PAGE_PATH, PAGE_JS)
        .style(STYLES_PATH, STYLES_CSS)
}

/// Register the console UI. Call after the `android::*` functions.
pub fn register(iii: &Arc<IIIClient>) {
    console_ui().register(iii);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_builder_accepts_the_assets() {
        let _ = console_ui();
    }

    #[test]
    fn embedded_page_is_esm() {
        assert!(PAGE_JS.contains("export"), "built page.js looks wrong");
    }

    #[test]
    fn embedded_styles_are_scoped() {
        assert!(
            STYLES_CSS.contains(r#"[data-iii-ui="android"]"#)
                || STYLES_CSS.contains("[data-iii-ui=android]"),
            "built styles.css must be scoped under the worker's data-iii-ui attribute"
        );
    }
}
