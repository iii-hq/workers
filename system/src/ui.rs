//! The system worker's console UI (authoring: ade/skills/injectable-ui.md):
//! "Machine", a section of a chat's Context panel with the processor, memory
//! and disk of this machine, off until the person ticks it.
//!
//! Two assets, `system/page.js` and `system/styles.css`, built from `ui/` by
//! `build.rs` and embedded, so the worker stays one binary. The shared
//! `iii-console-ui` crate serves them (`system::ui-content`, one
//! `ade::ui::asset` observer each); `III_SYSTEM_UI_WATCH=1` reloads them
//! from `ui/dist` while they are worked on.

use std::sync::Arc;

use iii_console_ui::ConsoleUi;
use iii_sdk::IIIClient;

const PAGE_JS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/ui/dist/page.js"));
const STYLES_CSS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/ui/dist/styles.css"));

fn console_ui() -> ConsoleUi {
    ConsoleUi::new("system")
        .script("system/page.js", PAGE_JS)
        .style("system/styles.css", STYLES_CSS)
}

pub fn register(iii: &Arc<IIIClient>) {
    console_ui().register(iii);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_assets_are_built_scoped_and_accepted() {
        // The builder panics on a path or kind the ADE worker would refuse.
        let _ = console_ui();
        assert!(PAGE_JS.contains("system-machine"), "page.js looks wrong");
        assert!(STYLES_CSS.contains("[data-iii-ui=system]"), "not scoped");
    }
}
