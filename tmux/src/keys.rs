//! What to type into a pane for each thing the person (or their chat) does
//! to a terminal agent: answer or approve a prompt, send a message, stop.
//!
//! Pure functions over the screen text, so every choice is testable without
//! tmux. The keys are chosen from what the screen shows: the numbered
//! options of the prompt (`❯ 1. Yes`), a `(y/n)` question, or, when the
//! options cannot be told, the typed text followed by Enter.

/// One thing sent to a pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Press {
    /// Typed as written (`send-keys -l`, or a bracketed paste when it has
    /// several lines).
    Text(String),
    /// A named key (`Enter`, `Escape`, `C-c`).
    Key(&'static str),
}

/// Bottom lines of the screen the options are read from.
const TAIL_LINES: usize = 16;

/// A numbered option of a prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub number: u32,
    pub label: String,
}

fn tail(screen: &str) -> Vec<&str> {
    let mut lines: Vec<&str> = screen
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
    let keep = lines.len().saturating_sub(TAIL_LINES);
    lines.drain(..keep);
    lines
}

/// The numbered options the prompt at the bottom of the screen shows, in
/// order (`❯ 1. Yes`, `  2. No`, `› 3) Skip`). Only the last run of
/// consecutive numbers starting at 1 counts: earlier numbered lists of the
/// agent's own output are not the prompt.
pub fn choices(screen: &str) -> Vec<Choice> {
    let mut found: Vec<Choice> = Vec::new();
    for line in tail(screen) {
        let trimmed = line.trim_start_matches(|c: char| {
            c.is_whitespace() || matches!(c, '❯' | '›' | '>' | '│' | '●' | '○' | '◉' | '*')
        });
        let digits: String = trimmed.chars().take_while(char::is_ascii_digit).collect();
        let rest = &trimmed[digits.len()..];
        let label = rest
            .strip_prefix('.')
            .or_else(|| rest.strip_prefix(')'))
            .map(str::trim);
        match (digits.parse::<u32>(), label) {
            (Ok(1), Some(label)) if !label.is_empty() => {
                found.clear();
                found.push(Choice {
                    number: 1,
                    label: label.to_owned(),
                });
            }
            (Ok(number), Some(label))
                if !label.is_empty()
                    && found.last().is_some_and(|last| last.number + 1 == number) =>
            {
                found.push(Choice {
                    number,
                    label: label.to_owned(),
                });
            }
            _ => {}
        }
    }
    found
}

/// Whether the screen asks a `(y/n)` question.
fn yes_no(screen: &str) -> bool {
    tail(screen).iter().rev().take(4).any(|line| {
        let line = line.to_ascii_lowercase();
        ["(y/n)", "[y/n]", "(y/n/", "[y/n/"]
            .iter()
            .any(|marker| line.contains(marker))
    })
}

fn starts_with_word(label: &str, word: &str) -> bool {
    label
        .to_ascii_lowercase()
        .strip_prefix(word)
        .is_some_and(|rest| !rest.starts_with(|c: char| c.is_alphanumeric()))
}

/// A "No" that rejects outright. "No, and tell the agent what to do" opens a
/// feedback field, so denying uses Escape there, which every supported agent
/// takes as "no".
fn plain_no(choice: &Choice) -> bool {
    starts_with_word(&choice.label, "no")
        && !["tell", "differently", "instead"]
            .iter()
            .any(|word| choice.label.to_ascii_lowercase().contains(word))
}

/// The keys that say yes: the number of the first "Yes" option (a digit
/// selects it at once in Claude Code and in Codex), else `y` for a `(y/n)`
/// question. `None` when the screen shows neither.
pub fn approve(screen: &str) -> Option<Vec<Press>> {
    let options = choices(screen);
    if let Some(yes) = options
        .iter()
        .find(|choice| starts_with_word(&choice.label, "yes"))
    {
        return Some(vec![Press::Text(yes.number.to_string())]);
    }
    yes_no(screen).then(|| vec![Press::Text("y".into()), Press::Key("Enter")])
}

/// The keys that say no: the number of a plain "No" option, `n` for a
/// `(y/n)` question, else Escape when the screen shows a numbered prompt.
/// `None` when the screen shows no prompt at all.
pub fn deny(screen: &str) -> Option<Vec<Press>> {
    let options = choices(screen);
    if let Some(no) = options.iter().find(|choice| plain_no(choice)) {
        return Some(vec![Press::Text(no.number.to_string())]);
    }
    if yes_no(screen) {
        return Some(vec![Press::Text("n".into()), Press::Key("Enter")]);
    }
    (!options.is_empty()).then(|| vec![Press::Key("Escape")])
}

/// The keys for an answer: the option's number when `text` is a number of
/// the prompt or the exact label of one of its options, else the text itself
/// followed by Enter.
pub fn answer(screen: &str, text: &str) -> Vec<Press> {
    let wanted = text.trim();
    let options = choices(screen);
    let picked = options.iter().find(|choice| {
        wanted
            .parse::<u32>()
            .is_ok_and(|number| number == choice.number)
            || choice.label.eq_ignore_ascii_case(wanted)
    });
    match picked {
        Some(choice) => vec![Press::Text(choice.number.to_string())],
        None => message(text),
    }
}

/// The keys for a message typed at the agent's prompt.
pub fn message(text: &str) -> Vec<Press> {
    vec![Press::Text(text.to_owned()), Press::Key("Enter")]
}

/// The key that interrupts the agent's turn. Claude Code, Codex, opencode and
/// Gemini CLI all cancel on Escape, and Ctrl-C there can end the whole
/// program; an agent this worker does not know gets Ctrl-C.
pub fn interrupt(agent_id: &str) -> &'static str {
    match agent_id {
        "claude" | "codex" | "opencode" | "gemini" => "Escape",
        _ => "C-c",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLAUDE: &str = include_str!("../tests/fixtures/claude-permission.txt");
    const CODEX: &str = include_str!("../tests/fixtures/codex-permission.txt");

    fn text(value: &str) -> Press {
        Press::Text(value.into())
    }

    #[test]
    fn the_options_are_read_from_the_prompt() {
        let claude = choices(CLAUDE);
        assert_eq!(claude.len(), 3);
        assert_eq!(claude[0].label, "Yes");
        assert!(claude[2].label.starts_with("No, and tell Claude"));
        let codex = choices(CODEX);
        assert_eq!(
            codex.iter().map(|c| c.number).collect::<Vec<_>>(),
            [1, 2, 3]
        );
        assert!(choices("nothing here\n> hello").is_empty());
    }

    #[test]
    fn an_earlier_numbered_list_is_not_the_prompt() {
        let screen =
            "Plan:\n1. read\n2. write\n3. test\n\nDo you want to proceed?\n❯ 1. Yes\n  2. No\n";
        let options = choices(screen);
        assert_eq!(options.len(), 2);
        assert_eq!(options[1].label, "No");
    }

    #[test]
    fn approve_picks_the_yes_number() {
        assert_eq!(approve(CLAUDE), Some(vec![text("1")]));
        assert_eq!(approve(CODEX), Some(vec![text("1")]));
        // "Yes" is wherever it is.
        let screen = "Edit file?\n  1. No\n❯ 2. Yes, allow\n";
        assert_eq!(approve(screen), Some(vec![text("2")]));
        let screen = "Edit file?\n  1. Skip\n❯ 2. Yes, allow\n";
        assert_eq!(approve(screen), Some(vec![text("2")]));
    }

    #[test]
    fn deny_picks_a_plain_no_else_escape() {
        // Both agents word their last option "No, and tell ...": Escape.
        assert_eq!(deny(CLAUDE), Some(vec![Press::Key("Escape")]));
        assert_eq!(deny(CODEX), Some(vec![Press::Key("Escape")]));
        let screen = "Apply?\n❯ 1. Yes\n  2. No\n";
        assert_eq!(deny(screen), Some(vec![text("2")]));
    }

    #[test]
    fn a_yes_no_question_takes_y_or_n_and_enter() {
        let screen = "Overwrite the file? (y/n)";
        assert_eq!(approve(screen), Some(vec![text("y"), Press::Key("Enter")]));
        assert_eq!(deny(screen), Some(vec![text("n"), Press::Key("Enter")]));
    }

    #[test]
    fn without_a_prompt_nothing_is_guessed() {
        assert_eq!(approve("› Ask Codex to do anything"), None);
        assert_eq!(deny("› Ask Codex to do anything"), None);
    }

    #[test]
    fn an_answer_is_a_number_a_label_or_typed_text() {
        assert_eq!(answer(CLAUDE, "2"), vec![text("2")]);
        assert_eq!(answer(CLAUDE, "yes"), vec![text("1")]);
        assert_eq!(
            answer(CLAUDE, "use the staging database"),
            vec![text("use the staging database"), Press::Key("Enter")]
        );
        assert_eq!(
            answer("What is your name?", "Ana"),
            vec![text("Ana"), Press::Key("Enter")]
        );
        // A number the prompt does not have is text.
        assert_eq!(answer(CLAUDE, "9"), vec![text("9"), Press::Key("Enter")]);
    }

    #[test]
    fn interrupt_is_escape_for_known_agents() {
        assert_eq!(interrupt("claude"), "Escape");
        assert_eq!(interrupt("codex"), "Escape");
        assert_eq!(interrupt("aider"), "C-c");
    }
}
