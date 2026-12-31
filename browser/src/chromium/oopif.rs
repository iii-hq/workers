//! Chromium 159 to 161 lays a frame of another site out at the wrong size when
//! the page is emulated at another pixel ratio than the browser paints at.
//!
//! Such a frame is drawn by a process of its own, which these versions tell the
//! page's emulated ratio along with a size in the pixels the browser paints: in
//! a browser that paints at 2, a frame of 300x300 in a page emulated at 1 takes
//! itself for 600x600, and shows its top left quarter. Nothing sent to the frame
//! mends it (it refuses an emulation of its own), and neither does a reload or a
//! resize: only the two being the same. Older versions gave the frame the
//! browser's own ratio, and so do later ones (crbug.com/590532657, fixed in
//! 162.0.8248).

/// The first version that has the fault, and the first without it again.
const FROM: [u32; 4] = [159, 0, 0, 0];
const UNTIL: [u32; 4] = [162, 0, 8248, 0];

/// Whether this Chromium has it: `159.0.8154.59`, as a product
/// (`HeadlessChrome/159.0.8154.59`) or as `chrome --version` prints it.
pub fn needs_one_ratio(version: &str) -> bool {
    let number = |word: &str| -> Option<[u32; 4]> {
        let mut parts = word.rsplit('/').next()?.split('.').map(str::parse);
        let mut next = || parts.next()?.ok();
        Some([next()?, next()?, next()?, next()?])
    };
    version
        .split_whitespace()
        .find_map(number)
        .is_some_and(|number| (FROM..UNTIL).contains(&number))
}

#[cfg(test)]
mod tests {
    use super::needs_one_ratio;

    #[test]
    fn only_the_versions_with_the_fault_have_it() {
        for version in [
            "HeadlessChrome/159.0.8154.59",
            "Chrome/159.0.8154.113",
            "Google Chrome for Testing 161.0.8219.4 ",
            "162.0.8247.0",
        ] {
            assert!(needs_one_ratio(version), "{version}");
        }
        for version in [
            "HeadlessChrome/151.0.7922.34",
            "Chromium 158.0.8127.107 snap",
            "Chrome/162.0.8248.0",
            "Chrome/170.0.9000.1",
            // Nothing to go by: as every version but these few.
            "Chrome/159",
            "Lightpanda/1.0",
            "",
        ] {
            assert!(!needs_one_ratio(version), "{version}");
        }
    }
}
