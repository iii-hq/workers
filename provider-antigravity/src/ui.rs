//! The ADE setup screen: Settings > Antigravity and the provider card of
//! Manage models, both led by the same checklist (install, sign in, models).
//!
//! The page is a hand-written ES module (`react` and `@iii-dev/console-ui`
//! resolve through the console's import map), embedded as is: no `ui/` build.
//! shortcut: hand-written ESM skips buildWorkerUi's scope, token and lint
//! checks; move to ui/page.tsx + buildWorkerUi if the page grows or needs a
//! terminal.

use std::sync::Arc;

use iii_console_ui::ConsoleUi;
use iii_sdk::IIIClient;

use crate::WORKER_ID;
use crate::antigravity::INSTALL_COMMAND;
use crate::configuration::config_id;

pub const PAGE_PATH: &str = "provider-antigravity/page.js";
pub const STYLES_PATH: &str = "provider-antigravity/styles.css";

const PAGE_JS: &str = include_str!("../assets/page.js");
const STYLES_CSS: &str = include_str!("../assets/styles.css");

/// The served page: the two constants it reads, then the module. The provider
/// card links to the Settings entry, whose id Compose picks.
pub fn page_js(config_id: &str) -> String {
    let quote = |text: &str| serde_json::Value::from(text).to_string();
    format!(
        "const CONFIG_ID = {};\nconst INSTALL_COMMAND = {};\n{PAGE_JS}",
        quote(config_id),
        quote(INSTALL_COMMAND)
    )
}

fn console_ui(config_id: &str) -> ConsoleUi {
    // Styles first, so the form never paints unstyled.
    ConsoleUi::new(WORKER_ID)
        .style(STYLES_PATH, STYLES_CSS)
        .script(PAGE_PATH, page_js(config_id))
}

/// Call once, after the worker's functions are registered.
pub fn register(iii: &Arc<IIIClient>) {
    console_ui(config_id()).register(iii);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_starts_with_the_two_constants_it_reads() {
        let page = page_js("provider-antigravity");
        let prelude = format!(
            "const CONFIG_ID = \"provider-antigravity\";\nconst INSTALL_COMMAND = {};\n",
            serde_json::Value::from(INSTALL_COMMAND)
        );
        assert!(page.starts_with(&prelude), "{}", &page[..200]);
        assert!(page.ends_with(PAGE_JS));
    }

    #[test]
    fn every_style_rule_is_scoped_to_the_provider_antigravity_scope() {
        let selectors: Vec<&str> = STYLES_CSS
            .split('}')
            .map(|rule| rule.split('{').next().unwrap_or_default().trim())
            .filter(|selector| !selector.is_empty())
            .flat_map(|selector| selector.split(',').map(str::trim))
            .collect();
        assert!(!selectors.is_empty());
        for selector in selectors {
            assert!(
                selector.starts_with("[data-iii-ui=\"provider-antigravity\"] "),
                "{selector}"
            );
        }
    }
}
