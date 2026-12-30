//! The page in ADE's settings, built from `ui/` and embedded here.
use std::sync::Arc;

use iii_console_ui::ConsoleUi;
use iii_sdk::IIIClient;

const PAGE_JS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/ui/dist/page.js"));
const STYLES_CSS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/ui/dist/styles.css"));

fn console_ui() -> ConsoleUi {
    ConsoleUi::new("writing")
        .script("writing/page.js", PAGE_JS)
        .style("writing/styles.css", STYLES_CSS)
}

/// Call once, after the worker's own functions are registered.
pub fn register(iii: &Arc<IIIClient>) {
    iii_console_ui::register_configuration_identity(
        iii,
        "writing",
        crate::configuration::config_id(),
    );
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
    fn embedded_page_is_nonempty_esm() {
        assert!(PAGE_JS.contains("export"));
    }

    #[test]
    fn embedded_styles_are_scoped() {
        assert!(
            STYLES_CSS.contains(r#"[data-iii-ui="writing"]"#)
                || STYLES_CSS.contains("[data-iii-ui=writing]")
        );
    }
}
