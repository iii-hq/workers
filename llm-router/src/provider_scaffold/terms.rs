//! Words a recogniser listens for, cut to what one service takes.

/// What a service accepts. It refuses the whole recording for one term too
/// many or too long, so what does not fit is left out before it is asked.
#[derive(Debug, Clone, Copy)]
pub struct TermLimits {
    pub count: usize,
    /// Of one term.
    pub chars: usize,
    /// Of one term.
    pub words: usize,
    /// Letters the service does not take.
    pub refused: &'static [char],
}

/// `src/acme-web.ts` is four words: a service splits a term where it is said apart.
fn spoken_words(term: &str) -> usize {
    term.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .count()
}

/// The first `terms` that fit, each once whatever its case, on one line.
pub fn fitting(terms: &[String], limits: TermLimits) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    terms
        .iter()
        .map(|term| term.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|term| {
            term.chars().any(char::is_alphanumeric)
                && !term.contains(|c: char| c.is_control() || limits.refused.contains(&c))
                && term.chars().count() <= limits.chars
                && spoken_words(term) <= limits.words
        })
        .filter(|term| seen.insert(term.to_lowercase()))
        .take(limits.count)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMITS: TermLimits = TermLimits {
        count: 3,
        chars: 12,
        words: 2,
        refused: &['<', '['],
    };

    fn fit(terms: &[&str]) -> Vec<String> {
        let terms: Vec<String> = terms.iter().map(|term| term.to_string()).collect();
        fitting(&terms, LIMITS)
    }

    #[test]
    fn what_does_not_fit_is_left_out_and_the_rest_stays() {
        assert_eq!(
            fit(&[
                "acme-web",
                "far too long a term",
                "a b c",
                "<b>",
                "x[0]",
                " ",
                "--"
            ]),
            ["acme-web"]
        );
        // A name in one piece is several words all the same.
        assert_eq!(fit(&["a-b", "a-b-c", "a.b_c"]), ["a-b"]);
        // Letters are counted, not bytes.
        assert_eq!(fit(&["éééééééééééé"]), ["éééééééééééé"]);
    }

    #[test]
    fn each_goes_once_on_one_line_and_the_first_ones_win() {
        assert_eq!(
            fit(&["Acme\n web", "acme web", "b", "c", "d"]),
            ["Acme web", "b", "c"]
        );
        assert!(fit(&[]).is_empty());
    }
}
