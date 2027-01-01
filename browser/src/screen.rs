//! The handlers of the person's own screens, known by their whole names: only
//! they are told what happens in a browser profile that is closed to agents.
//! The names are those of `iii-cloud/src/screen.rs`, which a test holds this to.
//!
//! A name is no proof here either: whoever has a connection of their own can
//! register a handler by it.

/// Whether an observer's target is a handler that one of the screens registers
/// for itself: `iii::<…>::console-<id>`, of the console's page and of the iii
/// app on Android and Apple, or `iii-desktop::on-event::<12 hex>`, of the app
/// for the computer.
pub fn is_a_screens(target: &str) -> bool {
    if let Some(id) = target.strip_prefix("iii-desktop::on-event::") {
        return id.len() == 12 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    }
    let Some((start, id)) = target.rsplit_once("::console-") else {
        return false;
    };
    let between = start.strip_prefix("iii::");
    between.is_some_and(|between| between.split("::").all(|part| !part.is_empty()))
        && id.len() >= 8
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_screens_handler_is_known_by_its_whole_name() {
        for target in [
            "iii::browser-ui::frames::r1::console-3f0e8a52-7c1b-4e0e-9a53-0c5b8f3f7a11",
            // A page that isn't served securely makes its id another way.
            "iii::browser-ui::lifecycle::console-mb2k1x9q-8f3k2a",
            "iii::browser-ui::on-navigated::android-3::console-android-4f2a9c1e7b30-0a1b2c3d",
            "iii::browser-ui::on-navigated::apple-12::console-apple-4F2A9C1E7B30-0a1b2c3d",
            "iii-desktop::on-event::0a1b2c3d4e5f",
            "iii::a::console-12345678",
        ] {
            assert!(is_a_screens(target), "{target}");
        }
        for target in [
            "",
            "iii::x",
            "iii::a::console-",
            "iii::a::console-1234567",
            "iii::a::console-1234567_",
            "iii::a::console-12345678::more",
            "iii::a::Console-12345678",
            "iii::console-12345678",
            "iii::::console-12345678",
            "iii::a::::console-12345678",
            "iii-x::a::console-12345678",
            "x::iii::a::console-12345678",
            " iii::a::console-12345678",
            "iii-desktop::on-event::0a1b2c3d4e5",
            "iii-desktop::on-event::0a1b2c3d4e5f0",
            "iii-desktop::on-event::0A1B2C3D4E5F",
            "iii-desktop::on-event::a::0a1b2c3d4e5f",
            "x::iii-desktop::on-event::0a1b2c3d4e5f",
            "harness::observer::deliver",
            "my-worker::on-tab",
        ] {
            assert!(!is_a_screens(target), "{target}");
        }
    }

    /// The apps' names are written down there, from the apps' source.
    #[test]
    fn the_names_are_those_iii_cloud_knows() {
        let source = include_str!("../../iii-cloud/src/screen.rs");
        let known = source
            .split_once("fn each_screens_own_handlers_are_known()")
            .and_then(|(_, rest)| rest.split_once("let all"))
            .and_then(|(_, rest)| rest.split_once("];"))
            .map(|(list, _)| list)
            .expect("the list in iii-cloud/src/screen.rs");
        let handlers = known
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .flat_map(|line| line.split('"').skip(1).step_by(2))
            .filter(|name| name.contains("::"));
        let mut screens = Vec::new();
        for handler in handlers {
            // The others are for a voice, or of pages with no browser in them.
            let ours = handler.starts_with("iii::") || handler.contains("::on-event::");
            assert_eq!(is_a_screens(handler), ours, "{handler}");
            screens.extend(ours.then_some(handler));
        }
        for part in ["::console-android-", "::console-apple-", "::on-event::"] {
            assert!(screens.iter().any(|name| name.contains(part)), "{part}");
        }
        // How long an id is, for the page and for the app for the computer.
        for rule in ["id.len() >= 8", "what == \"on-event\" && hex(id, 12)"] {
            assert!(source.contains(rule), "no `{rule}` in iii-cloud's");
        }
    }
}
