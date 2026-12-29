//! What other people wrote, made safe to hand on: nothing hidden in it, and not longer than somebody asked for.
use crate::error::is_hidden;

/// `text` without characters nobody can see. Line breaks and tabs stay.
pub fn clean(text: &str) -> String {
    text.chars()
        .filter(|c| matches!(c, '\n' | '\t') || !(c.is_control() || is_hidden(*c)))
        .collect()
}

/// A piece of a long text, and where the next one begins. `None`: the text ends here.
#[derive(Debug, PartialEq)]
pub struct Piece {
    pub text: String,
    pub next: Option<usize>,
}

/// At most `most` characters of `text` from the character `from` on.
pub fn piece(text: &str, from: usize, most: usize) -> Piece {
    let mut rest = text.chars().skip(from);
    let piece: String = rest.by_ref().take(most).collect();
    let is_more = rest.next().is_some();
    Piece {
        next: is_more.then(|| from + most),
        text: piece,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a17c_what_nobody_can_see_is_gone() {
        let hidden = "a\u{200B}b\u{202E}c\u{E0049}\u{E0067}d\u{FEFF}\u{0007}e\r\n\tf";
        assert_eq!(clean(hidden), "abcde\n\tf");
        assert_eq!(clean("Grüße 😀 日本"), "Grüße 😀 日本");
    }

    #[test]
    fn a15_the_pieces_make_the_whole_text() {
        let text = "Grüße aus Zürich 😀. ".repeat(20);
        let (mut all, mut from) = (String::new(), Some(0));
        while let Some(at) = from {
            let next = piece(&text, at, 7);
            assert!(next.text.chars().count() <= 7);
            all.push_str(&next.text);
            from = next.next;
        }
        assert_eq!(all, text);
        assert_eq!(piece("abc", 0, 3).next, None);
        assert_eq!(
            piece("abc", 9, 3),
            Piece {
                text: String::new(),
                next: None
            }
        );
    }
}
