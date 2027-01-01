// Ported from T3 Code's path.ts. Copyright (c) 2026 T3 Tools Inc.
// Used under the MIT License: https://opensource.org/license/mit

//! A project's name as the name of its folder.

use icu_normalizer::DecomposingNormalizerBorrowed;

const MOST: usize = 64;

/// Small letters, digits and single dashes, which every disk, shell and tool
/// takes: "Größe & Maß" is `grosse-mass`. `project` when nothing is left.
pub fn folder_name(name: &str) -> String {
    match plain(name) {
        None => "project".into(),
        Some(plain) if is_a_device(&plain) => format!("{plain}-project"),
        Some(plain) => plain,
    }
}

/// The same for anything that is to have such a name.
pub fn plain(name: &str) -> Option<String> {
    let mut letters = String::new();
    for c in name.chars() {
        match latin(c) {
            Some(plain) => letters.push_str(plain),
            None => letters.push(c),
        }
    }
    // Takes a letter and its accent apart.
    let letters = DecomposingNormalizerBorrowed::new_nfkd().normalize(&letters);
    let mut plain = String::new();
    let mut letters = letters.chars().peekable();
    while let Some(c) = letters.next() {
        if c.is_ascii_alphanumeric() {
            plain.push(c.to_ascii_lowercase());
        } else if is_apostrophe(c)
            && !plain.is_empty()
            && !plain.ends_with('-')
            && letters.peek().is_some_and(char::is_ascii_alphanumeric)
        {
            // Inside a word: "What's" is one, `what-s` are two.
        } else if !is_accent(c) && !plain.is_empty() && !plain.ends_with('-') {
            plain.push('-');
        }
    }
    plain.truncate(MOST);
    let plain = plain.trim_end_matches('-');
    (!plain.is_empty()).then(|| plain.into())
}

fn is_apostrophe(c: char) -> bool {
    matches!(c, '\'' | '\u{2019}' | '\u{2bc}')
}

fn is_accent(c: char) -> bool {
    matches!(c, '\u{300}'..='\u{36f}')
}

/// Windows has no files of these names.
fn is_a_device(name: &str) -> bool {
    let numbered = |start: &str| {
        let number = name.strip_prefix(start).map(str::as_bytes);
        matches!(number, Some([b'1'..=b'9']))
    };
    matches!(name, "con" | "prn" | "aux" | "nul") || numbered("com") || numbered("lpt")
}

/// Latin letters that are not a plain one with an accent.
fn latin(c: char) -> Option<&'static str> {
    Some(match c {
        'Ŀ' | 'ŀ' | 'Ł' | 'ł' => "l",
        'ŉ' | 'Ŋ' | 'ŋ' => "n",
        'Đ' | 'đ' | 'Ð' | 'ð' => "d",
        'ß' | 'ẞ' => "ss",
        'Ø' | 'ø' => "o",
        'Æ' | 'æ' => "ae",
        'Œ' | 'œ' => "oe",
        'Þ' | 'þ' => "th",
        'Ħ' | 'ħ' => "h",
        'ı' => "i",
        'ĸ' => "q",
        'Ŧ' | 'ŧ' => "t",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_gets_a_plain_name() {
        for (name, folder) in [
            ("web", "web"),
            ("Größe & Maß", "grosse-mass"),
            ("  Mein  Büro 🚀 ", "mein-buro"),
            // The accent as a character of its own, as macOS writes it.
            ("Bu\u{308}ro", "buro"),
            ("Łódź, tìm Ærø", "lodz-tim-aero"),
            ("What's wrong", "whats-wrong"),
            ("Don\u{2019}t l\u{2bc}ete", "dont-lete"),
            ("the users' 'own' app", "the-users-own-app"),
            ("../../etc/passwd", "etc-passwd"),
            (".git", "git"),
            ("-rf", "rf"),
            ("日本語", "project"),
            ("🚀", "project"),
            ("CON", "con-project"),
            ("lpt1", "lpt1-project"),
            ("com10", "com10"),
        ] {
            assert_eq!(folder_name(name), folder, "{name}");
        }
        assert_eq!(folder_name(&"x".repeat(200)), "x".repeat(MOST));
        // Cut at a dash.
        let cut = format!("{} b", "a".repeat(MOST - 1));
        assert_eq!(folder_name(&cut), "a".repeat(MOST - 1));
    }
}
