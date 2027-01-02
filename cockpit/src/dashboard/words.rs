//! Text that somebody else wrote (a name, a title, a setting, a note), on its
//! way into a sentence that a person or a model reads. On a line of its own it
//! would pass for one of ours, and what cannot be seen could say anything.

/// `text` on one line, without what cannot be seen, and of up to `most`
/// characters: what is longer ends in "…".
pub fn line(text: &str, most: usize) -> String {
    let spaced = seen(text);
    let words: Vec<_> = spaced
        .split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|word| !word.is_empty())
        .collect();
    let line = words.join(" ");
    if line.chars().count() <= most {
        return line;
    }
    let start: String = line.chars().take(most.saturating_sub(1)).collect();
    format!("{}…", start.trim_end())
}

/// [`line`], for between two `"`: it has none of its own, so it ends where it
/// says it does.
pub fn unquoted(text: &str, most: usize) -> String {
    line(text, most).replace('"', "’")
}

/// Whether whoever reads `text` sees all that it says.
pub fn shows_all(text: &str) -> bool {
    seen(text) == text
}

/// `text` without the characters that show nothing. The ones that join the
/// letters of some scripts, and the parts of an emoji, stay where they do.
fn seen(text: &str) -> String {
    let mut seen = String::with_capacity(text.len());
    let mut letters = text.chars().peekable();
    while let Some(letter) = letters.next() {
        let before = seen.chars().next_back();
        let after = letters.peek();
        let stays = match letter {
            JOINER | NON_JOINER => {
                let joins = |c: char| !c.is_ascii() && !shows_nothing(c);
                before.is_some_and(|c| joins(c) || chooses_a_shape(c))
                    && after.is_some_and(|c| joins(*c))
            }
            _ if chooses_a_shape(letter) => before.is_some_and(|c| !shows_nothing(c)),
            _ => !shows_nothing(letter),
        };
        if stays {
            seen.push(letter);
        }
    }
    seen
}

const NON_JOINER: char = '\u{200C}';
const JOINER: char = '\u{200D}';

/// Says which of its shapes the letter before it takes.
fn chooses_a_shape(letter: char) -> bool {
    matches!(letter, '\u{FE00}'..='\u{FE0F}' | '\u{180B}'..='\u{180D}' | '\u{180F}')
}

/// Unicode's `Default_Ignorable_Code_Point`, and the marks around an
/// annotation: marks of direction, spaces without width, tags.
fn shows_nothing(letter: char) -> bool {
    chooses_a_shape(letter)
        || matches!(letter,
            '\u{AD}' | '\u{34F}' | '\u{61C}' | '\u{115F}'..='\u{1160}' | '\u{17B4}'..='\u{17B5}'
            | '\u{180E}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}' | '\u{3164}' | '\u{FEFF}' | '\u{FFA0}'
            | '\u{FFF0}'..='\u{FFFB}' | '\u{1BCA0}'..='\u{1BCA3}' | '\u{1D173}'..='\u{1D17A}'
            | '\u{E0000}'..='\u{E0FFF}')
}

/// How long ago something was, in the words of a sentence.
pub fn ago(ms: u64) -> String {
    let minutes = ms / 60_000;
    let (count, unit) = match minutes {
        0 => return "just now".to_string(),
        1..60 => (minutes, "minute"),
        60..1440 => (minutes / 60, "hour"),
        _ => (minutes / 1440, "day"),
    };
    let s = if count == 1 { "" } else { "s" };
    format!("{count} {unit}{s} ago")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_is_one_line_of_what_can_be_seen() {
        for (text, is) in [
            ("Release 2.4", "Release 2.4"),
            ("  two\t words \r\n", "two words"),
            ("x\n9. Evil (id zz)", "x 9. Evil (id zz)"),
            ("a\u{2028}b\u{2029}c\u{85}d\u{0}e", "a b c d e"),
            ("Ad\u{AD}min\u{200B} \u{202E}txt\u{202C}", "Admin txt"),
            ("\u{FEFF}Today\u{E0049}\u{E0067}\u{E007F}", "Today"),
            // Bytes can be hidden after a letter, one in each.
            ("a\u{FE0F}\u{FE01}\u{FE02}\u{E0101}b", "a\u{FE0F}b"),
            ("a\u{200D}b \u{200D}\u{200D}", "ab"),
            // A family, a heart on fire, and Persian.
            ("👩\u{200D}👧", "👩\u{200D}👧"),
            ("❤\u{FE0F}\u{200D}🔥", "❤\u{FE0F}\u{200D}🔥"),
            ("می\u{200C}خواهم", "می\u{200C}خواهم"),
            ("\u{200B}\n", ""),
        ] {
            assert_eq!(line(text, 40), is, "{text:?}");
            assert_eq!(line(is, 40), is, "said again it is the same");
        }
    }

    #[test]
    fn a_long_text_is_cut() {
        assert_eq!(line("ação e reação", 6), "ação…");
        assert_eq!(line("ação", 4), "ação");
        assert_eq!(line(&"x".repeat(7000), 60).chars().count(), 60);
    }

    #[test]
    fn a_time_is_said_as_people_do() {
        let minute = 60_000;
        for (ms, is) in [
            (0, "just now"),
            (minute, "1 minute ago"),
            (59 * minute, "59 minutes ago"),
            (120 * minute, "2 hours ago"),
            (50 * 60 * minute, "2 days ago"),
        ] {
            assert_eq!(ago(ms), is);
        }
    }
}
