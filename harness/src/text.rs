//! Text helpers shared by what the harness writes in one line: titles, list
//! items, headings.

/// Trim, collapse every run of whitespace (line breaks included) to one
/// space, and cut at `max` characters.
pub fn one_line(raw: &str, max: usize) -> String {
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed
        .chars()
        .take(max)
        .collect::<String>()
        .trim_end()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_trimmed_collapsed_and_cut() {
        assert_eq!(
            one_line("  Fixing   the\nlogin\t form  ", 140),
            "Fixing the login form"
        );
        assert_eq!(one_line(&"é".repeat(200), 140).chars().count(), 140);
        assert_eq!(one_line("ab cd", 3), "ab");
        assert_eq!(one_line(" \n ", 140), "");
    }
}
