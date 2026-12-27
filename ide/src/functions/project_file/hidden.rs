//! Characters nobody sees, with which a text can look like another one.

/// Whether a text has a character nobody sees. An emoji can be made of several
/// signs with such characters between them, and there they are meant.
pub fn has_hidden(text: &str) -> bool {
    let letters: Vec<char> = text.chars().collect();
    letters.iter().enumerate().any(|(at, &letter)| {
        let before = at.checked_sub(1).map(|at| letters[at]);
        let is_meant = match letter {
            '\u{fe0f}' => before.is_some_and(is_sign),
            '\u{200d}' => {
                before.is_some_and(|before| is_sign(before) || before == '\u{fe0f}')
                    && letters.get(at + 1).is_some_and(|&after| is_sign(after))
            }
            _ => false,
        };
        is_hidden(letter) && !is_meant
    })
}

fn is_sign(letter: char) -> bool {
    !letter.is_ascii() && !letter.is_alphanumeric() && !letter.is_whitespace() && !is_hidden(letter)
}

/// Control characters, those that turn the direction of a text around, and
/// those that take no room or look like a blank.
pub fn is_hidden(letter: char) -> bool {
    letter.is_control()
        || matches!(
            letter,
            '\u{ad}'
                | '\u{34f}'
                | '\u{61c}'
                | '\u{115f}'..='\u{1160}'
                | '\u{17b4}'..='\u{17b5}'
                | '\u{180b}'..='\u{180f}'
                | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}'
                | '\u{2800}'
                | '\u{3164}'
                | '\u{fe00}'..='\u{fe0f}'
                | '\u{feff}'
                | '\u{ffa0}'
                | '\u{fff0}'..='\u{fffb}'
                | '\u{1bca0}'..='\u{1bca3}'
                | '\u{1d173}'..='\u{1d17a}'
                | '\u{e0000}'..='\u{e0fff}'
        )
}
