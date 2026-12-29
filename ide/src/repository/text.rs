//! Words of a stranger's, for people to read.

/// Characters nobody sees, or that turn the text around them the other way.
pub fn is_unseen(c: char) -> bool {
    matches!(c, '\u{ad}' | '\u{61c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
        | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{e0000}'..='\u{e007f}')
}

/// `text` in one line that is what it looks like, with at most `most`
/// characters.
pub fn shown(text: &str, most: usize) -> String {
    let odd = |c: char| c.is_control() || is_unseen(c);
    let text = text.chars().take(most);
    text.map(|c| {
        if odd(c) {
            char::REPLACEMENT_CHARACTER
        } else {
            c
        }
    })
    .collect()
}

/// `\\?\D:\web` as `D:\web`: the first is how Windows writes a path without
/// links, and nobody else does. `None` where the short form would be another
/// place: Windows drops dots and spaces at the end of a name there, and takes
/// some names for devices.
#[cfg(any(windows, test))]
pub fn short(path: &str) -> Option<&str> {
    let short = path.strip_prefix(r"\\?\")?;
    let (drive, names) = short.split_once(r":\")?;
    let is_drive = drive.len() == 1 && drive.as_bytes()[0].is_ascii_alphabetic();
    let same = |name: &str| {
        let device = name.split('.').next().unwrap_or_default().trim_end();
        let device = device.to_ascii_uppercase();
        let numbered = |kind: &str| {
            device
                .strip_prefix(kind)
                .is_some_and(|n| n.chars().count() == 1)
        };
        let is_device =
            matches!(&*device, "CON" | "PRN" | "AUX" | "NUL") || numbered("COM") || numbered("LPT");
        !name.ends_with(['.', ' ']) && !is_device
    };
    (is_drive && names.split('\\').all(same)).then_some(short)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_strangers_text_is_what_it_looks_like() {
        assert_eq!(
            shown("a\u{1b}[2Jb\nc\u{202e}d\u{2066}e", 99),
            "a\u{fffd}[2Jb\u{fffd}c\u{fffd}d\u{fffd}e"
        );
        assert_eq!(shown("parts/日本語 é", 99), "parts/日本語 é");
        assert_eq!(shown("abcdef", 3), "abc");
    }

    // Prevents: another folder than the one that was looked at.
    #[test]
    fn a_path_is_only_short_where_that_is_the_same_place() {
        assert_eq!(short(r"\\?\D:\a\web"), Some(r"D:\a\web"));
        assert_eq!(short(r"\\?\D:\a b\web.git\.x"), Some(r"D:\a b\web.git\.x"));
        assert_eq!(short(r"\\?\D:\"), Some(r"D:\"));
        for path in [
            r"D:\web",
            r"\\?\UNC\server\share\web",
            r"\\?\Volume{1}\web",
            r"\\?\C:\own.",
            r"\\?\C:\own \web",
            r"\\?\C:\nul\web",
            r"\\?\C:\Com1.txt",
        ] {
            assert_eq!(short(path), None, "{path}");
        }
    }
}
