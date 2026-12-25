//! A shell command line taken apart, for a permission check: its commands,
//! their words as the shell passes them, and the files it redirects to.
//!
//! Only what can be told without running it: a line with a substitution, a
//! variable, a subshell, a here-document, a comment or an unfinished quote
//! is not taken apart ([`read`] answers `None`), and nobody may call it
//! allowed by its text.

/// The longest line that is read, as Claude Code's own analysis.
const LINE_MAX: usize = 10_000;

/// Commands that run the command after them.
const WRAPPERS: [&str; 8] = [
    "timeout", "time", "nice", "nohup", "stdbuf", "command", "builtin", "noglob",
];

/// Variables that change no program's meaning: an allow rule sees past them.
const HARMLESS_VARIABLES: [&str; 8] = [
    "NODE_ENV",
    "LANG",
    "LC_ALL",
    "TZ",
    "NO_COLOR",
    "FORCE_COLOR",
    "RUST_BACKTRACE",
    "RUST_LOG",
];

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Word {
    /// As the program gets it: quotes and escapes gone, nothing expanded.
    pub text: String,
    /// As written.
    pub raw: String,
    /// It has a `*`, `?` or `[` the shell expands.
    pub glob: bool,
    /// It starts with a `~` the shell expands.
    pub tilde: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Redirect {
    pub target: Word,
    pub writes: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Join {
    First,
    /// `&&`: it runs after the one before it went well.
    And,
    /// `;`, `|`, `||`, `&` or a new line.
    Other,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Command {
    pub words: Vec<Word>,
    pub redirects: Vec<Redirect>,
    pub join: Join,
}

impl Command {
    /// The command as written, its redirections and extra spaces left out.
    pub fn text(&self) -> String {
        text(&self.words)
    }

    /// The command as an allow rule may name it: as written, and without
    /// the wrappers and the harmless variables before it.
    pub fn allowed_as(&self) -> Vec<&[Word]> {
        let mut forms = vec![&self.words[..]];
        let mut words = &self.words[..];
        while let Some(rest) = unwrapped(words, false) {
            forms.push(rest);
            words = rest;
        }
        forms
    }

    /// Every form a deny or ask rule may name: past any variable, any
    /// wrapper and its options, and a plain `xargs`.
    pub fn refused_as(&self) -> Vec<&[Word]> {
        let mut forms = vec![&self.words[..]];
        let mut words = &self.words[..];
        while let Some(rest) = unwrapped(words, true) {
            forms.push(rest);
            words = rest;
        }
        forms
    }
}

pub fn text(words: &[Word]) -> String {
    let words: Vec<&str> = words.iter().map(|word| word.raw.as_str()).collect();
    words.join(" ")
}

/// `words` without what stands before the command: one variable or one
/// wrapper. `any`: whatever variable or option it is.
fn unwrapped(words: &[Word], any: bool) -> Option<&[Word]> {
    let (first, rest) = words.split_first()?;
    if rest.is_empty() {
        return None;
    }
    if let Some((name, _)) = first.raw.split_once('=')
        && is_name(name)
    {
        return (any || HARMLESS_VARIABLES.contains(&name)).then_some(rest);
    }
    let name = first.text.as_str();
    if name == "xargs" {
        return (!rest[0].text.starts_with('-')).then_some(rest);
    }
    if !WRAPPERS.contains(&name) {
        return None;
    }
    let mut at = 0;
    if any {
        while at < rest.len() && (rest[at].text.starts_with('-') || is_duration(&rest[at].text)) {
            at += 1;
        }
    } else if name == "timeout" {
        // `timeout 30 npm test`; with an option it is asked about.
        if !is_duration(&rest[0].text) {
            return None;
        }
        at = 1;
    }
    let rest = &rest[at..];
    // `command -v` looks a command up; other options are not told apart.
    (!rest.is_empty() && !rest[0].text.starts_with('-')).then_some(rest)
}

fn is_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn is_duration(word: &str) -> bool {
    let number = word.trim_end_matches(['s', 'm', 'h', 'd']);
    !number.is_empty() && number.chars().all(|c| c.is_ascii_digit() || c == '.')
}

/// The commands of `line`, or `None` when its text does not tell them all.
pub fn read(line: &str) -> Option<Vec<Command>> {
    if line.len() > LINE_MAX {
        return None;
    }
    let mut lexer = Lexer::default();
    let mut chars = line.trim().chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next()? {
                '\n' => return None,
                next => lexer.push(next, &format!("\\{next}")),
            },
            '\'' => {
                let mut raw = String::from("'");
                lexer.begin();
                loop {
                    let next = chars.next()?;
                    raw.push(next);
                    if next == '\'' {
                        break;
                    }
                    lexer.word.text.push(next);
                }
                lexer.word.raw.push_str(&raw);
            }
            '"' => {
                lexer.begin();
                lexer.word.raw.push('"');
                loop {
                    let next = chars.next()?;
                    match next {
                        '$' | '`' => return None,
                        '\\' => {
                            let escaped = chars.next()?;
                            if escaped == '\n' {
                                return None;
                            }
                            if !matches!(escaped, '"' | '\\' | '$' | '`') {
                                lexer.word.text.push('\\');
                            }
                            lexer.word.text.push(escaped);
                            lexer.word.raw.push('\\');
                            lexer.word.raw.push(escaped);
                        }
                        '"' => {
                            lexer.word.raw.push('"');
                            break;
                        }
                        _ => {
                            lexer.word.text.push(next);
                            lexer.word.raw.push(next);
                        }
                    }
                }
            }
            '$' | '`' | '(' | ')' | '{' | '}' => return None,
            '#' if !lexer.in_word => return None,
            ' ' | '\t' => lexer.end_word(),
            '\n' | ';' => lexer.end_command(Join::Other)?,
            '&' => match chars.peek() {
                Some('&') => {
                    chars.next();
                    lexer.end_command(Join::And)?;
                }
                Some('>') => {
                    chars.next();
                    if chars.peek() == Some(&'>') {
                        chars.next();
                    }
                    lexer.end_word();
                    lexer.redirect(true)?;
                }
                _ => lexer.end_command(Join::Other)?,
            },
            '|' => {
                if matches!(chars.peek(), Some('|' | '&')) {
                    chars.next();
                }
                lexer.end_command(Join::Other)?;
                lexer.owed = true;
            }
            '<' | '>' => {
                // `2>`: the digits before it are no word.
                if lexer.in_word
                    && !lexer.word.raw.is_empty()
                    && lexer.word.raw.chars().all(|c| c.is_ascii_digit())
                {
                    lexer.drop_word();
                } else {
                    lexer.end_word();
                }
                let mut writes = c == '>';
                match chars.peek() {
                    Some('<') => return None,
                    Some('>') => {
                        writes = true;
                        chars.next();
                    }
                    Some('|') => {
                        chars.next();
                    }
                    Some('&') => {
                        chars.next();
                        lexer.duplicates = true;
                    }
                    _ => {}
                }
                lexer.redirect(writes)?;
            }
            c if c.is_control() => return None,
            '*' | '?' | '[' => {
                lexer.word.glob = true;
                lexer.push(c, &c.to_string());
            }
            '~' if !lexer.in_word => {
                lexer.push('~', "~");
                lexer.word.tilde = true;
            }
            c => lexer.push(c, &c.to_string()),
        }
    }
    lexer.finish()
}

#[derive(Default)]
struct Lexer {
    commands: Vec<Command>,
    words: Vec<Word>,
    redirects: Vec<Redirect>,
    word: Word,
    in_word: bool,
    /// The next word is the target of a redirection (whether it writes).
    pending: Option<bool>,
    /// That redirection copies a descriptor (`>&1`).
    duplicates: bool,
    join: Option<Join>,
    /// The last separator needs a command after it.
    owed: bool,
}

impl Lexer {
    fn begin(&mut self) {
        self.in_word = true;
    }

    fn push(&mut self, c: char, raw: &str) {
        self.begin();
        self.word.text.push(c);
        self.word.raw.push_str(raw);
    }

    fn drop_word(&mut self) {
        self.word = Word::default();
        self.in_word = false;
    }

    fn redirect(&mut self, writes: bool) -> Option<()> {
        self.pending.is_none().then(|| self.pending = Some(writes))
    }

    fn end_word(&mut self) {
        if !self.in_word {
            return;
        }
        self.in_word = false;
        let word = std::mem::take(&mut self.word);
        match self.pending.take() {
            Some(writes) => {
                let copies = std::mem::take(&mut self.duplicates)
                    && (word.raw == "-" || word.raw.chars().all(|c| c.is_ascii_digit()));
                if !copies {
                    self.redirects.push(Redirect {
                        target: word,
                        writes,
                    });
                }
            }
            None => self.words.push(word),
        }
    }

    /// `None` when there is no command before the separator.
    fn end_command(&mut self, next: Join) -> Option<()> {
        self.end_word();
        if self.pending.is_some() || self.words.is_empty() {
            return None;
        }
        self.commands.push(Command {
            words: std::mem::take(&mut self.words),
            redirects: std::mem::take(&mut self.redirects),
            join: self.join.replace(next).unwrap_or(Join::First),
        });
        self.owed = next == Join::And;
        Some(())
    }

    fn finish(mut self) -> Option<Vec<Command>> {
        self.end_word();
        if self.words.is_empty() && self.redirects.is_empty() && self.pending.is_none() {
            // A line may end in `;` or `&`, not in `&&` or `|`.
            return (!self.owed && !self.commands.is_empty()).then_some(self.commands);
        }
        self.end_command(Join::Other)?;
        Some(self.commands)
    }
}

/// The words of what may be the commands of a line that [`read`] does not
/// take apart, those nested in it too: enough to find a rule that refuses
/// one, never to allow one.
pub fn pieces(line: &str) -> Vec<Command> {
    line.split(['\n', ';', '&', '|', '(', ')', '`', '{', '}'])
        .filter_map(|piece| {
            let words: Vec<Word> = piece
                .split_whitespace()
                .skip_while(|word| SHELL_WORDS.contains(word))
                .map(|raw| Word {
                    text: raw.replace(['"', '\'', '\\'], ""),
                    raw: raw.to_string(),
                    glob: raw.contains(['*', '?', '[']),
                    tilde: raw.starts_with('~'),
                })
                .collect();
            (!words.is_empty()).then_some(Command {
                words,
                redirects: Vec::new(),
                join: Join::Other,
            })
        })
        .collect()
}

/// Words of the shell's own that a command may follow.
const SHELL_WORDS: [&str; 9] = [
    "if", "then", "else", "elif", "while", "until", "do", "!", "$",
];

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<Vec<String>> {
        read(line)
            .unwrap_or_else(|| panic!("{line}"))
            .iter()
            .map(|c| c.words.iter().map(|w| w.text.clone()).collect())
            .collect()
    }

    #[test]
    fn a_line_is_taken_apart_as_the_shell_does() {
        assert_eq!(
            words(r#"git commit -m "a; b && c" && npm test | head -5; ls"#),
            [
                vec!["git", "commit", "-m", "a; b && c"],
                vec!["npm", "test"],
                vec!["head", "-5"],
                vec!["ls"],
            ]
        );
        assert_eq!(words(r"cat a\ b 'c'\''d'"), [["cat", "a b", "c'd"]]);
        assert_eq!(words("ls -la;"), [["ls", "-la"]]);
        assert_eq!(words("sleep 1 &"), [["sleep", "1"]]);
        let joins: Vec<Join> = read("a && b; c").unwrap().iter().map(|c| c.join).collect();
        assert_eq!(joins, [Join::First, Join::And, Join::Other]);
    }

    #[test]
    fn a_redirection_is_told_apart_from_the_command() {
        let line = "make 2>&1 >out.txt 2>>err.txt <in.txt >/dev/null";
        let command = &read(line).unwrap()[0];
        assert_eq!(command.text(), "make");
        let files: Vec<(&str, bool)> = command
            .redirects
            .iter()
            .map(|r| (r.target.text.as_str(), r.writes))
            .collect();
        assert_eq!(
            files,
            [
                ("out.txt", true),
                ("err.txt", true),
                ("in.txt", false),
                ("/dev/null", true)
            ]
        );
        let command = &read("make &> all.txt").unwrap()[0];
        assert_eq!(command.redirects[0].target.text, "all.txt");
        let command = &read("make >& all.txt").unwrap()[0];
        assert_eq!(command.redirects[0].target.text, "all.txt");
    }

    #[test]
    fn what_its_text_does_not_tell_is_not_taken_apart() {
        for line in [
            "echo $(rm -rf x)",
            "echo `rm x`",
            "echo \"$(rm x)\"",
            "cat $FILE",
            "(cd a; ls)",
            "{ ls; }",
            "for f in a; do rm $f; done",
            "cat <<EOF",
            "cat <<< x",
            "diff <(ls a) <(ls b)",
            "npm test &&",
            "ls |",
            "&& ls",
            "ls ;; ls",
            "echo 'open",
            "echo \"open",
            "ls # rm",
            "ls >",
            "ls \\\n rm",
            "",
        ] {
            assert_eq!(read(line), None, "{line}");
        }
        assert_eq!(read(&"a".repeat(LINE_MAX + 1)), None);
    }

    #[test]
    fn a_rule_sees_past_what_stands_before_a_command() {
        let forms = |line: &str, refused: bool| -> Vec<String> {
            let command = read(line).unwrap().remove(0);
            let forms = if refused {
                command.refused_as()
            } else {
                command.allowed_as()
            };
            forms.into_iter().map(text).collect()
        };
        assert_eq!(
            forms("NODE_ENV=test timeout 30 npm test", false),
            [
                "NODE_ENV=test timeout 30 npm test",
                "timeout 30 npm test",
                "npm test"
            ]
        );
        // A variable that may change what the program does.
        assert_eq!(forms("PATH=/x npm test", false), ["PATH=/x npm test"]);
        assert_eq!(forms("command -v npm", false), ["command -v npm"]);
        assert!(forms("PATH=/x timeout -k 5 30 rm -r x", true).contains(&"rm -r x".to_string()));
        assert!(forms("xargs rm -r", true).contains(&"rm -r".to_string()));
    }

    #[test]
    fn the_pieces_of_any_line_show_the_commands_nested_in_it() {
        let found: Vec<String> = pieces("if true; then echo \"$(git clean -f)\"; fi")
            .iter()
            .map(Command::text)
            .collect();
        assert!(found.contains(&"git clean -f".to_string()), "{found:?}");
    }
}
