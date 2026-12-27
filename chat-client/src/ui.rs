//! The worker's page in the ADE: `ui/`, built by `build.rs` and embedded, so the worker stays one binary.
//!
//! `III_CHAT_CLIENT_UI_WATCH` (a folder, or `1` for `ui/dist`) serves the files from there and changes open pages as
//! they change.

use std::sync::Arc;

use iii_console_ui::ConsoleUi;
use iii_sdk::IIIClient;

const PAGE_JS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/ui/dist/page.js"));
const STYLES_CSS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/ui/dist/styles.css"));

fn console_ui() -> ConsoleUi {
    ConsoleUi::new(crate::WORKER_NAME)
        .script("chat-client/page.js", PAGE_JS)
        .style("chat-client/styles.css", STYLES_CSS)
}

pub fn register(iii: &Arc<IIIClient>) {
    console_ui().register(iii);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_is_embedded_and_its_styles_are_its_own() {
        // The builder panics on a path or kind the ADE would refuse.
        let _ = console_ui();
        assert!(PAGE_JS.contains("export"));
        assert!(STYLES_CSS.contains("[data-iii-ui=chat-client]"));
    }
}
