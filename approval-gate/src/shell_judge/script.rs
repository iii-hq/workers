//! Taking a line for `sh -c` apart into the commands it runs.
//!
//! This is not a shell. It reads the few forms whose meaning is certain (plain
//! words, quotes without a substitution in them, `&&`, `||`, `;`, `|` and a new
//! line between commands, output thrown away) and refuses every line that has
//! anything else. So a character nobody thought of asks a person.

use super::Why;

const UNREAD: Why = Why::Unread("the line has something the gate cannot take apart for sure");

/// Output thrown away, or both outputs joined: the redirections that write
/// nothing. They stand alone, after a command's name.
const HARMLESS_REDIRECTIONS: [&str; 3] = ["2>/dev/null", ">/dev/null", "2>&1"];

/// The commands of `line`, each as its words.
pub(super) fn commands(line: &str) -> Result<Vec<Vec<String>>, Why> {
    let mut commands = Vec::new();
    let mut words: Vec<String> = Vec::new();
    // The last operator needs a command after it.
    let mut joined = false;
    let mut rest = line;
    while let Some(next) = rest.chars().next() {
        let operator = ["&&", "||", "|", ";", "\n"]
            .into_iter()
            .find(|operator| rest.starts_with(operator));
        if let Some(operator) = operator {
            rest = &rest[operator.len()..];
            let joins = !matches!(operator, ";" | "\n");
            match (words.is_empty(), operator) {
                (false, _) => {
                    commands.push(std::mem::take(&mut words));
                    joined = joins;
                }
                // Blank lines, also after `&&` or `|`.
                (true, "\n") => {}
                (true, _) => return Err(UNREAD),
            }
        } else if matches!(next, ' ' | '\t') {
            rest = &rest[1..];
        } else if let Some(after) = harmless_redirection(rest) {
            if words.is_empty() {
                return Err(UNREAD);
            }
            rest = after;
        } else {
            let (word, after) = word(rest)?;
            words.push(word);
            joined = false;
            rest = after;
        }
    }
    if !words.is_empty() {
        commands.push(words);
    }
    if joined || commands.is_empty() {
        return Err(UNREAD);
    }
    Ok(commands)
}

/// What follows one of [`HARMLESS_REDIRECTIONS`] at the start of `rest`.
fn harmless_redirection(rest: &str) -> Option<&str> {
    HARMLESS_REDIRECTIONS
        .iter()
        .filter_map(|redirection| rest.strip_prefix(redirection))
        .find(|after| after.is_empty() || after.starts_with(ends_word))
}

fn ends_word(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | ';' | '|' | '&')
}

/// The word `rest` starts with, plain characters and quoted parts, and what
/// follows it.
fn word(mut rest: &str) -> Result<(String, &str), Why> {
    let mut word = String::new();
    while let Some(next) = rest.chars().next().filter(|c| !ends_word(*c)) {
        if matches!(next, '\'' | '"') {
            let (quoted, after) = rest[1..].split_once(next).ok_or(UNREAD)?;
            // Between double quotes `$` and a backtick run or read something, a
            // backslash changes what follows, `!` is history in some shells.
            if quoted.contains('\0') || (next == '"' && quoted.contains(['$', '`', '\\', '!'])) {
                return Err(UNREAD);
            }
            word.push_str(quoted);
            rest = after;
        } else if is_plain(next) || (next == '=' && word.starts_with('-')) {
            // `--name=value`; elsewhere `=` may set a variable.
            word.push(next);
            rest = &rest[1..];
        } else {
            return Err(UNREAD);
        }
    }
    // A single `&` ends a word but is no operator here: the caller meets it as
    // the start of a word that has none.
    if rest.starts_with('&') && !rest.starts_with("&&") {
        return Err(UNREAD);
    }
    Ok((word, rest))
}

/// A character that means itself outside quotes, wherever it stands in a word.
/// Not among them: `* ? [` (a file's name may look like an option), `~ $`,
/// `{ }`, `( )`, `< >`, `#`, `!`, `=` (but see [`word`]), `^`, `\` and all that
/// isn't ASCII.
fn is_plain(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/' | ',' | ':' | '+' | '@' | '%')
}
