//! Exact edits: a piece of a page for another. All of them happen, or none.

use crate::error::{Res, bad, codes, refuse};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub old: String,
    pub new: String,
    /// Every place where `old` is, rather than the one.
    pub all: bool,
}

/// The page after `edits`, one after the other, and how many places changed.
pub fn apply(page: &str, edits: &[Edit]) -> Res<(String, usize)> {
    let mut page = page.to_string();
    let mut changed = 0;
    for (index, edit) in edits.iter().enumerate() {
        let which = match edits.len() {
            1 => "`old`".to_string(),
            _ => format!("`old` of edit {}", index + 1),
        };
        if edit.old.is_empty() {
            return Err(bad(format!("{which} is empty")));
        }
        let places: Vec<usize> = page.match_indices(&edit.old).map(|(at, _)| at).collect();
        match places.len() {
            0 => return Err(refuse(codes::NOT_ONCE, near(&page, &edit.old, &which))),
            1 => {}
            _ if edit.all => {}
            count => {
                let lines: Vec<_> = places
                    .iter()
                    .take(8)
                    .map(|at| line_of(&page, *at).to_string())
                    .collect();
                let more = if count > 8 { ", …" } else { "" };
                return Err(refuse(
                    codes::NOT_ONCE,
                    format!(
                        "{which} is there {count} times, on lines {}{more}. Give more of what is \
                         around the one you mean, or `all: true`",
                        lines.join(", ")
                    ),
                ));
            }
        }
        page = page.replace(&edit.old, &edit.new);
        changed += places.len();
    }
    Ok((page, changed))
}

fn line_of(page: &str, at: usize) -> usize {
    page[..at].matches('\n').count() + 1
}

/// White space as one space: what differs only there reads the same.
fn squeezed(line: &str) -> String {
    line.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// How much two lines share: the words of one that the other has too.
fn alike(a: &str, b: &str) -> usize {
    let words = |text: &str| -> std::collections::HashSet<String> {
        text.split(|c: char| !c.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .map(str::to_string)
            .collect()
    };
    let (a, b) = (words(a), words(b));
    let both = a.intersection(&b).count();
    if both == 0 {
        return 0;
    }
    both * 1_000 / a.len().max(b.len())
}

/// Why `old` wasn't found, with the lines it may have meant.
fn near(page: &str, old: &str, which: &str) -> String {
    let lines: Vec<&str> = page.lines().collect();
    let wanted: Vec<String> = old
        .lines()
        .map(squeezed)
        .filter(|line| !line.is_empty())
        .collect();
    let Some(first) = wanted.first() else {
        return format!("{which} is only white space, and it isn't there");
    };
    let mut scores: Vec<(usize, usize)> = lines
        .iter()
        .enumerate()
        .map(|(at, line)| {
            let line = squeezed(line);
            let same = line == *first || (first.len() > 8 && line.contains(first.as_str()));
            (if same { 2_000 } else { alike(&line, first) }, at)
        })
        .filter(|(score, _)| *score >= 300)
        .collect();
    scores.sort_by_key(|(score, at)| (std::cmp::Reverse(*score), *at));
    let Some((best, _)) = scores.first() else {
        return format!("{which} isn't in the page, nor anything like it. Read it again");
    };
    let why = match best {
        2_000 => "is there with other white space, or goes on differently",
        _ => "isn't in the page",
    };
    let mut said = format!("{which} {why}. The nearest lines:");
    for (_, at) in scores.iter().take(3) {
        let from = *at;
        let to = (from + wanted.len().min(4)).min(lines.len());
        for (line, text) in lines.iter().enumerate().take(to).skip(from) {
            let text: String = text.chars().take(200).collect();
            said.push_str(&format!("\n{}: {text}", line + 1));
        }
        said.push_str("\n…");
    }
    said.trim_end_matches("\n…").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "<h1>Payment</h1>\n<p class=\"pix\">Pix</p>\n  <button>Pay</button>\n<p>Card</p>\n<button>Pay</button>\n";

    fn edit(old: &str, new: &str) -> Edit {
        Edit {
            old: old.into(),
            new: new.into(),
            all: false,
        }
    }

    #[test]
    fn a_piece_changes_and_the_rest_stays() {
        let edits = [
            edit("<h1>Payment</h1>", "<h1>How do you want to pay?</h1>"),
            // It sees what the one before it wrote.
            edit("want to pay?", "want to pay today?"),
            Edit {
                all: true,
                ..edit("<button>Pay</button>", "<button>Pay R$ 387</button>")
            },
        ];
        let (page, changed) = apply(PAGE, &edits).unwrap();
        assert_eq!(changed, 4);
        assert_eq!(
            page,
            "<h1>How do you want to pay today?</h1>\n<p class=\"pix\">Pix</p>\n  <button>Pay R$ 387</button>\n<p>Card</p>\n<button>Pay R$ 387</button>\n"
        );
    }

    #[test]
    fn one_that_isnt_there_once_says_where_it_may_be() {
        let twice = apply(PAGE, &[edit("<button>Pay</button>", "x")]).unwrap_err();
        assert_eq!(twice.code, codes::NOT_ONCE);
        assert!(twice.message.contains("2 times, on lines 3, 5"), "{twice}");

        let spaced =
            apply(PAGE, &[edit("<h1>Payment</h1>\n  <p class=\"pix\">", "x")]).unwrap_err();
        assert!(spaced.message.contains("other white space"), "{spaced}");
        assert!(
            spaced.message.contains("\n1: <h1>Payment</h1>\n2: <p"),
            "{spaced}"
        );

        let close = apply(PAGE, &[edit("<p class=\"pix\">PIX now</p>", "x")]).unwrap_err();
        assert!(
            close.message.contains("\n2: <p class=\"pix\">Pix</p>"),
            "{close}"
        );

        let far = apply(PAGE, &[edit("zebra crossing", "x")]).unwrap_err();
        assert!(far.message.contains("Read it again"), "{far}");
        assert_eq!(
            apply(PAGE, &[edit("", "x")]).unwrap_err().code,
            codes::BAD_REQUEST
        );
        assert_eq!(
            apply("", &[edit(" \n ", "x")]).unwrap_err().code,
            codes::NOT_ONCE
        );
    }

    #[test]
    fn one_that_fails_changes_nothing() {
        let edits = [edit("Payment", "Pay"), edit("nothing like this", "x")];
        let refused = apply(PAGE, &edits).unwrap_err();
        assert!(refused.message.starts_with("`old` of edit 2"), "{refused}");
    }
}
