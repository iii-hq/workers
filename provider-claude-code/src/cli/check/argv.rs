//! A command as the program gets it: its words, one after another, with no
//! shell between (`shell::exec` runs none, so `|` or `;` is a word too).
//!
//! What a shell line inside it would run (`bash -c '…'`) is only guessed at,
//! by [`pieces`]: enough to find a rule that refuses it, never to allow it.

use super::unfussy;

/// Programs that run the words after them, or a line they are given. A rule
/// that refuses a command finds it behind any of these.
const RUNNERS: [&str; 41] = [
    "ash",
    "bash",
    "busybox",
    "chroot",
    "command",
    "builtin",
    "csh",
    "dash",
    "doas",
    "env",
    "eval",
    "exec",
    "fish",
    "find",
    "flock",
    "ionice",
    "ksh",
    "nice",
    "noglob",
    "nohup",
    "parallel",
    "runuser",
    "script",
    "setsid",
    "sh",
    "ssh",
    "stdbuf",
    "strace",
    "su",
    "sudo",
    "taskset",
    "tcsh",
    "time",
    "timeout",
    "toybox",
    "unshare",
    "watch",
    "xargs",
    "zsh",
    "nsenter",
    "systemd-run",
];

/// How deep a line in a line in a line is looked into, and how many forms.
const DEPTH: usize = 4;
const FORMS: usize = 2_000;
/// How many words all the forms may have together: each is a copy.
const FORMS_WORDS: usize = 100_000;

/// A command longer than this, in words or bytes, is not looked into.
const WORDS: usize = 500;
const BYTES: usize = 32 * 1024;

/// Whether `argv` is too long to be told what it does.
pub fn is_too_long(argv: &[String]) -> bool {
    argv.len() > WORDS || argv.iter().map(String::len).sum::<usize>() > BYTES
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Word {
    /// As the program gets it.
    pub text: String,
    /// As a shell line would write it, which is what a rule reads.
    pub raw: String,
}

/// `argv` as the words of one command.
pub fn words(argv: &[String]) -> Vec<Word> {
    argv.iter()
        .map(|word| Word {
            text: word.clone(),
            raw: quoted(word),
        })
        .collect()
}

/// `word` as a shell takes it for one word.
fn quoted(word: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "_-./:=@%+,".contains(c);
    if !word.is_empty() && word.chars().all(plain) {
        word.to_string()
    } else {
        format!("'{}'", word.replace('\'', r"'\''"))
    }
}

pub fn text(words: &[Word]) -> String {
    let words: Vec<&str> = words.iter().map(|word| word.raw.as_str()).collect();
    words.join(" ")
}

/// The last part of a program's path.
pub fn program(word: &Word) -> &str {
    crate::cli::labels::basename(&word.text)
}

pub fn runs_another(words: &[Word]) -> bool {
    RUNNERS.contains(&&*unfussy(program(&words[0])))
}

/// The command as an allow rule may name it: as it is, and without the
/// programs before it that only time or detach it.
pub fn allowed_as(words: &[Word]) -> Vec<&[Word]> {
    let mut forms = vec![words];
    let mut words = words;
    loop {
        let rest = match (words[0].text.as_str(), &words[1..]) {
            // `timeout 30 npm test`; with an option it is asked about.
            ("timeout", [time, rest @ ..]) if is_duration(&time.text) => rest,
            ("nice" | "nohup", rest) => rest,
            _ => return forms,
        };
        if rest.first().is_none_or(|word| word.text.starts_with('-')) {
            return forms;
        }
        forms.push(rest);
        words = rest;
    }
}

fn is_duration(word: &str) -> bool {
    let number = word.strip_suffix(['s', 'm', 'h', 'd']).unwrap_or(word);
    !number.is_empty() && number.bytes().all(|c| c.is_ascii_digit())
}

/// Every form a rule that refuses may name: behind any [`RUNNERS`], its
/// options and variables, by the program's name alone, git's subcommand past
/// git's own options, and what the lines in it would run. The second value
/// is false when there were too many to list.
pub fn refused_as(words: &[Word]) -> (Vec<Vec<Word>>, bool) {
    let mut out = Forms::default();
    let whole = forms(words, 0, &mut out);
    (out.list, whole)
}

#[derive(Default)]
struct Forms {
    list: Vec<Vec<Word>>,
    words: usize,
}

impl Forms {
    fn push(&mut self, form: Vec<Word>) {
        self.words += form.len();
        self.list.push(form);
    }

    fn is_full(&self) -> bool {
        self.list.len() > FORMS || self.words > FORMS_WORDS
    }
}

fn forms(words: &[Word], depth: usize, out: &mut Forms) -> bool {
    if words.is_empty() {
        return true;
    }
    if depth > DEPTH || out.is_full() {
        return false;
    }
    named(words, out);
    let mut whole = true;
    if runs_another(words) || assigns(&words[0]) {
        for at in 1..words.len() {
            if out.is_full() {
                return false;
            }
            if !words[at].text.starts_with('-') {
                named(&words[at..], out);
            }
            let line = &words[at].text;
            if line.contains(|c: char| c.is_whitespace() || ";|&`$(){}<>".contains(c)) {
                for piece in pieces(line) {
                    whole &= forms(&piece, depth + 1, out);
                }
            }
        }
    }
    whole
}

/// `words`, by the program's name when a path names it, by that name in small
/// letters (a disk that ignores case runs `rm` for `RM`), and git's subcommand
/// without what stands before it.
fn named(words: &[Word], out: &mut Forms) {
    out.push(words.to_vec());
    let mut plain = words.to_vec();
    let own = program(&words[0]);
    let name = unfussy(own);
    for name in [own, &*name] {
        if name != plain[0].text {
            plain[0] = Word {
                text: name.to_string(),
                raw: quoted(name),
            };
            out.push(plain.clone());
        }
    }
    if name == "git" && words.get(1).is_some_and(|word| word.text.starts_with('-')) {
        for at in 2..words.len().min(12) {
            if !words[at].text.starts_with('-') {
                let mut form = vec![plain[0].clone()];
                form.extend_from_slice(&words[at..]);
                out.push(form);
            }
        }
    }
}

fn assigns(word: &Word) -> bool {
    word.text.split_once('=').is_some_and(|(name, _)| {
        !name.is_empty()
            && !name.starts_with(|c: char| c.is_ascii_digit())
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

/// The words of what may be the commands of a shell line, those nested in it
/// too.
pub fn pieces(line: &str) -> Vec<Vec<Word>> {
    // A `$` stays: what it stands for is not known.
    line.split(['\n', '\r', ';', '&', '|', '(', ')', '`', '{', '}', '<', '>'])
        .filter_map(|piece| {
            let words: Vec<Word> = piece
                .split_whitespace()
                .map(|raw| raw.trim_matches(['"', '\'']))
                .filter(|raw| !raw.is_empty())
                .skip_while(|word| SHELL_WORDS.contains(word))
                .map(|raw| Word {
                    text: raw.replace(['"', '\'', '\\'], ""),
                    raw: raw.to_string(),
                })
                .collect();
            (!words.is_empty()).then_some(words)
        })
        .collect()
}

/// Words of the shell's own that a command may follow.
const SHELL_WORDS: [&str; 9] = [
    "if", "then", "else", "elif", "while", "until", "do", "!", "exec",
];

#[cfg(test)]
pub fn split(line: &str) -> Vec<String> {
    // Of tests: words by spaces, `'…'` for one with a space.
    let mut out: Vec<String> = Vec::new();
    let mut open = false;
    let mut word: Option<String> = None;
    for c in line.chars() {
        match c {
            '\'' => {
                open = !open;
                word.get_or_insert_default();
            }
            ' ' if !open => out.extend(word.take()),
            c => word.get_or_insert_default().push(c),
        }
    }
    out.extend(word);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refused(line: &str) -> Vec<String> {
        let (forms, whole) = refused_as(&words(&split(line)));
        assert!(whole, "{line}");
        forms.iter().map(|form| text(form)).collect()
    }

    #[test]
    fn a_word_is_written_as_a_shell_would_take_it() {
        let argv = ["npm", "test", "it's; rm -rf /", "", "|"].map(String::from);
        assert_eq!(text(&words(&argv)), r"npm test 'it'\''s; rm -rf /' '' '|'");
    }

    #[test]
    fn a_refusal_sees_what_a_program_runs() {
        for (line, hidden) in [
            ("X=1 timeout -k 5 30 git push origin", "git push origin"),
            ("sudo -u someone -- git push", "git push"),
            ("bash -lc 'cd a && git push origin'", "git push origin"),
            ("env A=b sh -c 'echo $(git push)'", "git push"),
            ("/usr/bin/git push", "git push"),
            ("git -C .. -c a=b push", "git push"),
            ("git --git-dir x push", "git push"),
            ("find . -exec git push ;", "git push ';'"),
            ("xargs -n 1 git push", "git push"),
            ("bash -c 'bash -c \"git push\"'", "git push"),
        ] {
            assert!(refused(line).contains(&hidden.to_string()), "{line}");
        }
        // Only words of an ordinary program's.
        assert_eq!(refused("echo 'git push x'"), ["echo 'git push x'"]);
    }

    #[test]
    fn a_line_with_too_many_forms_is_not_told_whole() {
        let argv: Vec<String> = std::iter::repeat_n("env".to_string(), 3_000).collect();
        assert!(!refused_as(&words(&argv)).1);
        let deep = "$(".repeat(20) + "sh";
        let nested = format!("sh -c '{deep}'");
        refused_as(&words(&split(&nested)));
    }

    #[test]
    fn an_allow_rule_sees_past_what_only_times_a_command() {
        let forms = |line: &str| -> Vec<String> {
            allowed_as(&words(&split(line)))
                .into_iter()
                .map(text)
                .collect()
        };
        assert_eq!(
            forms("nohup timeout 30s npm test"),
            [
                "nohup timeout 30s npm test",
                "timeout 30s npm test",
                "npm test"
            ]
        );
        for alone in [
            // No shell reads the variable: it would be the program's name.
            "NODE_ENV=test npm test",
            "timeout -k 5 30 npm test",
            "env npm test",
            "bash -c 'npm test'",
        ] {
            assert_eq!(forms(alone).len(), 1, "{alone}");
        }
    }
}
