//! The injectable console page and the identity of the configuration entry.

use std::sync::Arc;

use iii_console_ui::ConsoleUi;
use iii_sdk::IIIClient;

pub const PAGE_PATH: &str = "control-plane/page.js";
pub const STYLES_PATH: &str = "control-plane/styles.css";

const PAGE_JS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/ui/dist/page.js"));
const STYLES_CSS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/ui/dist/styles.css"));

fn console_ui() -> ConsoleUi {
    ConsoleUi::new("control-plane")
        .script(PAGE_PATH, PAGE_JS)
        .style(STYLES_PATH, STYLES_CSS)
}

/// Registers `control-plane::ui-content` and the asset observers, and
/// `control-plane::configuration-id`.
pub fn register(iii: &Arc<IIIClient>) {
    iii_console_ui::register_configuration_identity(
        iii,
        "control-plane",
        crate::config::config_id(),
    );
    console_ui().register(iii);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_is_embedded_and_uses_the_consoles_react() {
        assert!(PAGE_JS.contains("export"), "built page.js looks wrong");
        assert!(PAGE_JS.contains("control-plane::activities::list"));
        assert!(!PAGE_JS.contains("__SECRET_INTERNALS_DO_NOT_USE"));
    }

    #[test]
    fn the_styles_are_scoped_to_the_worker() {
        assert!(
            STYLES_CSS.contains(r#"[data-iii-ui="control-plane"]"#)
                || STYLES_CSS.contains("[data-iii-ui=control-plane]")
        );
    }
}
