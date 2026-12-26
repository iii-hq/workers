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
}
