//! Which window is captured, which apps never are, and the picture's format.

use std::io::Cursor;

use image::{DynamicImage, ImageFormat, RgbaImage};

use super::shelf::Picture;
use crate::driver::encode_jpeg;

/// Largest picture; a larger window is scaled down.
const MAX_WIDTH: u32 = 2560;
const MAX_HEIGHT: u32 = 1600;
/// A picture stays a PNG (text is sharp) up to here. Models refuse images of
/// more than 5 MB, counted in base64.
const MAX_PNG: usize = 3_500_000;
const JPEG_QUALITY: u8 = 88;
/// A panel, a tooltip or a sharing sign in front of the window meant.
const SMALL: (u32, u32) = (200, 150);
/// Nobody can read a dialog smaller than this: it is an app's hidden helper.
const HIDDEN: u32 = 40;

/// The known apps that show passwords in plain text.
const PASSWORD_APPS: &[&str] = &[
    "1Password",
    "Bitwarden",
    "Buttercup",
    "Dashlane",
    "Enpass",
    "KeePass",
    "KeePassX",
    "KeePassXC",
    "KeePassium",
    "KeeWeb",
    "Keeper Password Manager",
    "Keychain Access",
    "LastPass",
    "MacPass",
    "NordPass",
    "Passwords",
    "Proton Pass",
    "RoboForm",
    "Secrets",
    "Strongbox",
];

/// A window of the app in front.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seen {
    pub title: String,
    pub width: u32,
    pub height: u32,
    /// A dialog its app waits for.
    pub modal: bool,
    /// Its app lets others take pictures of it.
    pub allowed: bool,
}

/// The one the person looks at, of the windows of the app in front, top first:
/// a dialog it waits for, however small, else the first that isn't small, else
/// the first with a title, else the largest.
/// Also one that isn't `allowed`: never the one behind it.
pub fn front(windows: &[Seen]) -> Option<usize> {
    let titled = |w: &Seen| !w.title.trim().is_empty();
    windows
        .iter()
        .position(|w| w.modal && w.width >= HIDDEN && w.height >= HIDDEN)
        .or_else(|| {
            windows
                .iter()
                .position(|w| w.width >= SMALL.0 && w.height >= SMALL.1)
        })
        .or_else(|| windows.iter().position(titled))
        .or_else(|| {
            (0..windows.len())
                .filter(|&i| windows[i].width > 0 && windows[i].height > 0)
                // The first of equals, which is the one on top.
                .min_by_key(|&i| {
                    std::cmp::Reverse(u64::from(windows[i].width) * u64::from(windows[i].height))
                })
        })
}

/// Whether one of the app's `names` is a password manager's, or on the
/// person's own list of apps never captured. `1Password` covers `1Password 7`.
pub fn is_excluded(names: &[&str], never: &[String]) -> bool {
    PASSWORD_APPS
        .iter()
        .copied()
        .chain(never.iter().map(String::as_str))
        .map(|entry| entry.trim().trim_end_matches(".app").to_lowercase())
        .filter(|entry| !entry.is_empty())
        .any(|entry| {
            names.iter().any(|name| {
                name.trim()
                    .to_lowercase()
                    .strip_prefix(&entry)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
            })
        })
}

/// The app's name in the path of its program, which macOS doesn't translate:
/// `/System/Applications/Passwords.app/Contents/MacOS/Passwords`. Of an app
/// inside another (a helper), the outer one.
pub fn app_of(program: &str) -> &str {
    program
        .split('/')
        .find_map(|part| part.strip_suffix(".app"))
        .unwrap_or_else(|| program.rsplit('/').next().unwrap_or(program))
}

pub fn encode(image: RgbaImage) -> Result<Picture, String> {
    let (w, h) = image.dimensions();
    if w == 0 || h == 0 {
        return Err("the picture is empty".to_string());
    }
    let scale = (f64::from(MAX_WIDTH) / f64::from(w))
        .min(f64::from(MAX_HEIGHT) / f64::from(h))
        .min(1.0);
    let sized = |side: u32| ((f64::from(side) * scale).round() as u32).max(1);
    let (width, height) = (sized(w), sized(h));
    let mut image = DynamicImage::ImageRgba8(image);
    if scale < 1.0 {
        image = image.resize_exact(width, height, image::imageops::FilterType::Triangle);
    }
    let mut bytes = Vec::new();
    image
        .write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
        .map_err(|e| format!("png encode failed: {e}"))?;
    let mut mime = "image/png";
    if bytes.len() > MAX_PNG {
        bytes = encode_jpeg(image, width, height, JPEG_QUALITY)?;
        mime = "image/jpeg";
    }
    Ok(Picture { bytes, mime })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(title: &str, width: u32, height: u32) -> Seen {
        Seen {
            title: title.to_string(),
            width,
            height,
            modal: false,
            allowed: true,
        }
    }

    #[test]
    fn the_window_behind_the_panels_is_meant() {
        assert_eq!(front(&[]), None);
        assert_eq!(front(&[seen("", 0, 0)]), None);
        let main = seen("report.md", 1200, 800);
        assert_eq!(
            front(&[seen("", 1200, 40), seen("Window", 66, 20), main.clone()]),
            Some(2)
        );
        assert_eq!(front(&[main.clone(), seen("other.md", 1200, 800)]), Some(0));
        let welcome = seen("", 900, 700);
        assert_eq!(front(&[welcome, main]), Some(0), "without a title");
        assert_eq!(front(&[seen("", 190, 100), seen("Note", 150, 90)]), Some(1));
        assert_eq!(
            front(&[seen("", 90, 20), seen("", 180, 140), seen("", 180, 140)]),
            Some(1)
        );
        let secret = Seen {
            allowed: false,
            ..seen("Vault", 900, 700)
        };
        assert_eq!(front(&[secret, seen("Settings", 900, 700)]), Some(0));
    }

    #[test]
    fn a_small_dialog_is_meant_and_not_the_window_behind_it() {
        let dialog = |allowed| Seen {
            modal: true,
            allowed,
            ..seen("", 300, 120)
        };
        let main = seen("report.md", 1200, 800);
        // Also one that can't be captured: then none is taken.
        for allowed in [true, false] {
            let panel = seen("", 1200, 40);
            assert_eq!(front(&[panel, dialog(allowed), main.clone()]), Some(1));
        }
        let helper = Seen {
            modal: true,
            ..seen("", 1, 1)
        };
        assert_eq!(front(&[helper, main]), Some(1));
    }

    #[test]
    fn an_excluded_app_is_known_by_any_of_its_names() {
        let never = vec!["Diary.app".to_string(), " ".to_string()];
        assert!(is_excluded(&["Tagebuch", "Diary"], &never));
        assert!(!is_excluded(&["Diary"], &[]));
        assert!(is_excluded(&["1Password"], &never));
        assert!(is_excluded(&["1password 7"], &never));
        assert!(is_excluded(&["Passwörter", "Passwords"], &never));
        assert!(!is_excluded(&["1PasswordNotes"], &never));
        assert!(!is_excluded(&["Safari", ""], &never));
        assert!(!is_excluded(&["Safari"], &[]));
    }

    #[test]
    fn a_program_belongs_to_its_outer_app() {
        assert_eq!(
            app_of("/System/Applications/Passwords.app/Contents/MacOS/Passwords"),
            "Passwords"
        );
        assert_eq!(
            app_of("/Applications/1Password.app/Contents/Library/Helper.app/Contents/MacOS/Helper"),
            "1Password"
        );
        assert_eq!(app_of("/usr/local/bin/tool"), "tool");
        assert_eq!(app_of(""), "");
    }

    #[test]
    fn a_picture_is_scaled_to_fit_and_never_up() {
        let size_of = |width, height| {
            let picture = encode(RgbaImage::new(width, height)).unwrap();
            assert_eq!(picture.mime, "image/png");
            let back = image::load_from_memory(&picture.bytes).unwrap();
            (back.width(), back.height())
        };
        assert_eq!(size_of(300, 200), (300, 200));
        assert_eq!(size_of(5120, 100), (2560, 50));
        assert_eq!(size_of(100, 3200), (50, 1600));
        assert!(encode(RgbaImage::new(0, 0)).is_err());
    }

    #[test]
    fn a_picture_too_heavy_as_png_becomes_a_jpeg() {
        // Noise, which PNG can't press together.
        let mut state = 1u32;
        let noise = RgbaImage::from_fn(1400, 1000, |_, _| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let [a, b, c, _] = state.to_be_bytes();
            image::Rgba([a, b, c, 255])
        });
        let picture = encode(noise).unwrap();
        assert_eq!(picture.mime, "image/jpeg");
        assert_eq!(&picture.bytes[..2], &[0xFF, 0xD8]);
    }
}
