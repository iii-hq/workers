//! The page of this worker in the console.

use std::sync::Arc;

use iii_console_ui::ConsoleUi;
use iii_sdk::IIIClient;

const PAGE_JS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/ui/dist/page.js"));
const STYLES_CSS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/ui/dist/styles.css"));

fn console_ui() -> ConsoleUi {
    ConsoleUi::new("usage")
        .script("usage/page.js", PAGE_JS)
        .style("usage/styles.css", STYLES_CSS)
}

pub fn register(iii: &Arc<IIIClient>) {
    console_ui().register(iii);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_console_takes_the_page() {
        let _ = console_ui();
        assert!(PAGE_JS.contains("usage::report"));
        assert!(
            !PAGE_JS.contains("__SECRET_INTERNALS_DO_NOT_USE"),
            "React is the console's"
        );
        assert!(STYLES_CSS.contains("data-iii-ui"));
    }
}
