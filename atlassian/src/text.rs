//! What other people wrote, made safe to hand on: nothing hidden in it, and no picture where it is only a name.

/// Zero width, direction marks, tag characters, variation selectors and the like: they show nothing and can carry a text.
/// U+FE0F isn't among them: emoji need it ([`clean`]).
fn is_hidden(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{034F}'
            | '\u{061C}'
            | '\u{115F}'..='\u{1160}'
            | '\u{17B4}'..='\u{17B5}'
            | '\u{180B}'..='\u{180F}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}'
            | '\u{3164}'
            | '\u{FE00}'..='\u{FE0E}'
            | '\u{FEFF}'
            | '\u{FFA0}'
            | '\u{FFF9}'..='\u{FFFB}'
            | '\u{1D173}'..='\u{1D17A}'
            | '\u{E0000}'..='\u{E0FFF}'
    )
}

/// `text` without characters nobody can see. Line breaks and tabs stay, and of several U+FE0F in a row the first.
pub fn clean(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        let again = c == '\u{FE0F}' && out.ends_with(c);
        if matches!(c, '\n' | '\t') || !(c.is_control() || is_hidden(c) || again) {
            out.push(c);
        }
    }
    out
}

/// A name or a title: on one line, and `![` as `! [`, so that whoever repeats it shows no picture.
pub fn plain(text: &str) -> String {
    let line: String = clean(text)
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .collect();
    line.replace("![", "! [")
}

/// The same for a text of several lines.
pub fn plain_lines(text: &str) -> String {
    let lines: Vec<String> = clean(text).lines().map(plain).collect();
    lines.join("\n")
}

/// The most characters of a name in an error, and the most names.
const MOST_NAME: usize = 60;
const MOST_NAMES: usize = 20;

/// One name of the site's in quotes, for an error.
pub fn quoted(name: &str) -> String {
    // The quotes go first: without one, two signs could come together.
    let name = plain(&name.replace('"', ""));
    let mut short: String = name.trim().chars().take(MOST_NAME).collect();
    if short.len() < name.trim().len() {
        short.push('…');
    }
    format!("\"{short}\"")
}

/// Names of the site's for an error: `"Bug", "Task" and 3 more`.
pub fn listed(names: impl IntoIterator<Item = String>) -> String {
    let all: Vec<String> = names.into_iter().collect();
    let shown = all.iter().take(MOST_NAMES).cloned().collect::<Vec<_>>();
    match all.len().saturating_sub(MOST_NAMES) {
        0 => shown.join(", "),
        more => format!("{} and {more} more", shown.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a17c_what_nobody_can_see_is_gone() {
        let hidden = "a\u{200B}b\u{202E}c\u{E0049}\u{E0067}d\u{FEFF}\u{0007}e\r\n\tf\u{FE01}\u{FE0E}\u{E0100}";
        assert_eq!(clean(hidden), "abcde\n\tf");
        assert_eq!(clean("Grüße 😀 日本 ❤\u{FE0F}"), "Grüße 😀 日本 ❤\u{FE0F}");
        assert_eq!(clean("❤\u{FE0F}\u{FE0F}\u{FE00}\u{FE0F}x"), "❤\u{FE0F}x");
    }

    #[test]
    fn a17b_a_title_is_no_picture() {
        for title in ["![x](u)", "!\u{200B}[x](u)", "!\u{FE00}[x](u)"] {
            assert_eq!(plain(title), "! [x](u)");
        }
        assert_eq!(plain("a\nb\tc! d [e]"), "a b c! d [e]");
    }

    #[test]
    fn names_in_an_error_are_short_quoted_and_few() {
        assert_eq!(quoted(" a \"b\" !\"[x](u) "), "\"a b ! [x](u)\"");
        assert_eq!(quoted(&"ä".repeat(61)), format!("\"{}…\"", "ä".repeat(60)));
        let names = |count: usize| listed((0..count).map(|at| at.to_string()));
        assert_eq!(names(2), "0, 1");
        assert!(names(20).ends_with(", 19"));
        assert!(names(23).ends_with(", 19 and 3 more"));
    }
}
