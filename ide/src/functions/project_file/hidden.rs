//! Characters nobody sees, with which a text can look like another one.

/// Whether a text has a character nobody sees. An emoji can be made of several
/// signs with such characters between them, and some scripts join or part their
/// letters with one: there they are meant.
pub fn has_hidden(text: &str) -> bool {
    let letters: Vec<char> = text.chars().collect();
    letters.iter().enumerate().any(|(at, &letter)| {
        let before = at.checked_sub(1).map(|at| letters[at]);
        let after = letters.get(at + 1).copied();
        let between = |is: fn(char) -> bool| before.is_some_and(is) && after.is_some_and(is);
        let is_meant = match letter {
            // `1️⃣`: a digit, this and the key around it.
            '\u{fe0f}' if after == Some('\u{20e3}') => {
                before.is_some_and(|before| matches!(before, '0'..='9' | '#' | '*'))
            }
            '\u{fe0f}' => before.is_some_and(is_sign),
            '\u{200c}' => between(is_of_a_joining_script),
            '\u{200d}' => {
                between(is_of_a_joining_script)
                    || before.is_some_and(|before| is_sign(before) || before == '\u{fe0f}')
                        && after.is_some_and(is_sign)
            }
            _ => false,
        };
        is_hidden(letter) && !is_meant
    })
}

fn is_sign(letter: char) -> bool {
    let is_letter = letter.is_alphanumeric() && !is_letter_and_sign(letter);
    !letter.is_ascii() && !is_letter && !letter.is_whitespace() && !is_hidden(letter)
}

/// Emoji that count as letters or numbers, such as `ℹ` and `🅿`.
fn is_letter_and_sign(letter: char) -> bool {
    matches!(
        letter,
        '\u{2139}'
            | '\u{24c2}'
            | '\u{3297}'
            | '\u{3299}'
            | '\u{1f170}'..='\u{1f171}'
            | '\u{1f17e}'..='\u{1f17f}'
            | '\u{1f201}'..='\u{1f251}'
    )
}

/// Arabic, the scripts of India and what comes after them in Unicode, up to
/// Mongolian: letters and the marks on them.
fn is_of_a_joining_script(letter: char) -> bool {
    matches!(letter, '\u{600}'..='\u{18af}') && !is_hidden(letter)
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
