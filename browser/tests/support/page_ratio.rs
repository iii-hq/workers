//! What a page of this machine's Chromium reads as `devicePixelRatio`.

use browser::chromium::{oopif, resolve_executable};
use browser::config::WorkerConfig;
use browser::functions::doctor::chromium_version;

/// The ratio a tab was given (1 as it opens), but for the versions whose pages
/// all have the browser's own (`chromium::oopif`): its `frame_density`.
pub fn page_ratio(given: f64, frame_density: f64) -> f64 {
    let one = resolve_executable(&WorkerConfig::default())
        .and_then(|found| chromium_version(&found.path))
        .is_some_and(|version| oopif::needs_one_ratio(&version));
    if one { frame_density } else { given }
}
