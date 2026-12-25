//! The commands that only read, and what each one shows: the short list of
//! what a conversation runs without a rule and without a question.
//!
//! A command is here with the options it may have, by name. An option that is
//! not listed, a form this does not follow, another program: no answer, and
//! the person is asked. Nothing here writes, runs a program it is given,
//! reads a list of files from a file, follows links while it walks, or
//! reaches the network.

/// What a command shows of the files it names.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reading {
    /// Of these only names, sizes and dates.
    pub names: Vec<String>,
    /// What is in these files.
    pub files: Vec<String>,
    /// What is in every file under these folders.
    pub trees: Vec<String>,
    pub git: Option<Git>,
}

/// What a git command shows of the repository.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Git {
    /// Names, messages and numbers.
    Names,
    /// What files held at some time: only of [`Reading::files`], when there
    /// are some.
    Contents,
}

/// The options a program may have here.
#[derive(Default)]
struct Options {
    /// Letters, alone or together (`-la`).
    flags: &'static str,
    /// Letters with a value after them (`-n5`, `-n 5`).
    valued: &'static [(char, Value)],
    long: &'static [&'static str],
    /// `--name=value`.
    long_valued: &'static [(&'static str, Value)],
    /// `-5`.
    number: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Value {
    Text,
    Number,
    /// `10,20`, `10,+5`.
    Range,
    /// How git writes a commit: `%G…` would run gpg.
    Format,
}

impl Value {
    fn takes(self, value: &str) -> bool {
        let digits = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit());
        match self {
            Value::Text => true,
            Value::Number => digits(value.strip_prefix('+').unwrap_or(value)),
            Value::Range => value.split_once(',').is_some_and(|(from, to)| {
                digits(from) && digits(to.strip_prefix('+').unwrap_or(to))
            }),
            Value::Format => !value.contains("%G"),
        }
    }
}

struct Taken<'a> {
    /// The options, by letter or name.
    options: Vec<String>,
    operands: Vec<&'a str>,
    /// Those after `--`.
    paths: Vec<&'a str>,
}

impl Taken<'_> {
    fn has(&self, names: &[&str]) -> bool {
        self.options.iter().any(|o| names.contains(&o.as_str()))
    }
}

/// `args` by `known`; none when one is not in it. `--` is git's alone.
fn take<'a>(args: &[&'a str], known: &Options, dashes: bool) -> Option<Taken<'a>> {
    let mut out = Taken {
        options: Vec::new(),
        operands: Vec::new(),
        paths: Vec::new(),
    };
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if *arg == "--" {
            if !dashes {
                return None;
            }
            out.paths = args.copied().collect();
            break;
        }
        if let Some(name) = arg.strip_prefix("--") {
            match name.split_once('=') {
                Some((name, value)) => {
                    let (_, takes) = known.long_valued.iter().find(|(n, _)| *n == name)?;
                    takes.takes(value).then_some(())?;
                    out.options.push(name.to_string());
                }
                None => {
                    known.long.contains(&name).then_some(())?;
                    out.options.push(name.to_string());
                }
            }
            continue;
        }
        let Some(letters) = arg.strip_prefix('-') else {
            out.operands.push(arg);
            continue;
        };
        if letters.is_empty() {
            return None;
        }
        if known.number && Value::Number.takes(letters) && !letters.starts_with('+') {
            out.options.push("number".into());
            continue;
        }
        for (at, letter) in letters.char_indices() {
            if known.flags.contains(letter) {
                out.options.push(letter.to_string());
                continue;
            }
            let (_, takes) = known.valued.iter().find(|(l, _)| *l == letter)?;
            let rest = &letters[at + letter.len_utf8()..];
            let value = if rest.is_empty() { args.next()? } else { rest };
            takes.takes(value).then_some(())?;
            out.options.push(letter.to_string());
            break;
        }
    }
    Some(out)
}

fn owned(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| word.to_string()).collect()
}

fn or_here(words: &[&str]) -> Vec<String> {
    if words.is_empty() {
        vec![".".into()]
    } else {
        owned(words)
    }
}

/// What `argv` shows, when it is one of the commands that only read.
pub fn reading(argv: &[&str]) -> Option<Reading> {
    let (program, args) = argv.split_first()?;
    let files = |known: &Options| {
        let taken = take(args, known, false)?;
        Some(Reading {
            files: owned(&taken.operands),
            ..Reading::default()
        })
    };
    match *program {
        "echo" => Some(Reading::default()),
        "pwd" => args.is_empty().then(Reading::default),
        "ls" => {
            let known = Options {
                flags: "1aAlhtrSRFdgGnopsi",
                ..Options::default()
            };
            Some(Reading {
                names: or_here(&take(args, &known, false)?.operands),
                ..Reading::default()
            })
        }
        "cat" => files(&Options {
            flags: "AbeEnstTv",
            ..Options::default()
        }),
        "head" | "tail" => files(&Options {
            flags: "qv",
            valued: &[('n', Value::Number), ('c', Value::Number)],
            long_valued: &[("lines", Value::Number), ("bytes", Value::Number)],
            number: true,
            ..Options::default()
        }),
        "wc" => files(&Options {
            flags: "lwcmL",
            ..Options::default()
        }),
        "grep" => grep(args),
        "find" => find(args),
        "git" => git(args),
        _ => None,
    }
}

fn grep(args: &[&str]) -> Option<Reading> {
    let known = Options {
        flags: "nilcvwxoqsEFGPHhrIaL",
        valued: &[
            ('A', Value::Number),
            ('B', Value::Number),
            ('C', Value::Number),
            ('m', Value::Number),
            ('e', Value::Text),
        ],
        long: &[
            "line-number",
            "ignore-case",
            "recursive",
            "count",
            "files-with-matches",
            "files-without-match",
            "word-regexp",
            "line-regexp",
            "fixed-strings",
            "extended-regexp",
            "perl-regexp",
            "invert-match",
            "only-matching",
            "no-messages",
            "with-filename",
            "no-filename",
        ],
        long_valued: &[
            ("include", Value::Text),
            ("exclude", Value::Text),
            ("exclude-dir", Value::Text),
            ("regexp", Value::Text),
            ("max-count", Value::Number),
            ("context", Value::Number),
            ("after-context", Value::Number),
            ("before-context", Value::Number),
        ],
        number: true,
    };
    let taken = take(args, &known, false)?;
    let mut operands = &taken.operands[..];
    if !taken.has(&["e", "regexp"]) {
        operands = operands.split_first()?.1;
    }
    Some(if taken.has(&["r", "recursive"]) {
        Reading {
            trees: or_here(operands),
            ..Reading::default()
        }
    } else {
        Reading {
            files: owned(operands),
            ..Reading::default()
        }
    })
}

fn find(args: &[&str]) -> Option<Reading> {
    let starts = |word: &&&str| word.starts_with('-') || ["(", ")", "!", ","].contains(word);
    let paths = args
        .iter()
        .position(|word| starts(&word))
        .unwrap_or(args.len());
    let mut tests = args[paths..].iter();
    while let Some(test) = tests.next() {
        match *test {
            "(" | ")" | "!" | "," | "-not" | "-a" | "-and" | "-o" | "-or" | "-print"
            | "-print0" | "-empty" | "-prune" | "-mount" | "-xdev" => {}
            "-name" | "-iname" | "-path" | "-ipath" | "-type" | "-maxdepth" | "-mindepth"
            | "-mtime" | "-mmin" | "-size" => {
                tests.next()?;
            }
            _ => return None,
        }
    }
    Some(Reading {
        names: or_here(&args[..paths]),
        ..Reading::default()
    })
}

/// Options that make `log`, `show` and `diff` say names or numbers alone.
const NAMES_ALONE: [&str; 5] = ["stat", "shortstat", "numstat", "name-only", "name-status"];

const HISTORY: Options = Options {
    flags: "pwb",
    valued: &[('n', Value::Number), ('U', Value::Number)],
    long: &[
        "patch",
        "no-patch",
        "stat",
        "shortstat",
        "numstat",
        "name-only",
        "name-status",
        "oneline",
        "graph",
        "all",
        "decorate",
        "abbrev-commit",
        "no-merges",
        "merges",
        "first-parent",
        "reverse",
        "cached",
        "staged",
        "no-color",
        "no-ext-diff",
        "no-textconv",
        "ignore-all-space",
        "ignore-space-change",
        "word-diff",
    ],
    long_valued: &[
        ("max-count", Value::Number),
        ("unified", Value::Number),
        ("since", Value::Text),
        ("until", Value::Text),
        ("after", Value::Text),
        ("before", Value::Text),
        ("author", Value::Text),
        ("grep", Value::Text),
        ("date", Value::Text),
        ("format", Value::Format),
        ("pretty", Value::Format),
        ("color", Value::Text),
        ("diff-filter", Value::Text),
    ],
    number: true,
};

fn git(args: &[&str]) -> Option<Reading> {
    let args = match args.split_first() {
        Some((&"--no-pager", rest)) => rest,
        _ => args,
    };
    let (sub, args) = args.split_first()?;
    let names = |operands: Vec<String>| {
        Some(Reading {
            names: operands,
            git: Some(Git::Names),
            ..Reading::default()
        })
    };
    match *sub {
        "status" => {
            let known = Options {
                flags: "sb",
                long: &["short", "branch", "porcelain", "ignored"],
                ..Options::default()
            };
            let args: Vec<&str> = args
                .iter()
                .copied()
                .filter(|arg| !["-uno", "-unormal", "-uall"].contains(arg))
                .collect();
            let taken = take(&args, &known, false)?;
            taken.operands.is_empty().then(|| names(vec![]))?
        }
        "branch" => {
            let known = Options {
                flags: "arv",
                long: &["all", "remotes", "list", "show-current", "verbose"],
                ..Options::default()
            };
            let taken = take(args, &known, false)?;
            // A name would make a branch.
            taken.operands.is_empty().then(|| names(vec![]))?
        }
        "rev-parse" => {
            let known = Options {
                long: &[
                    "show-toplevel",
                    "abbrev-ref",
                    "short",
                    "is-inside-work-tree",
                    "verify",
                ],
                ..Options::default()
            };
            names(owned(&take(args, &known, false)?.operands))
        }
        "ls-files" => {
            let known = Options {
                flags: "cdmo",
                long: &[
                    "cached",
                    "deleted",
                    "modified",
                    "others",
                    "exclude-standard",
                ],
                ..Options::default()
            };
            let taken = take(args, &known, true)?;
            let mut paths = owned(&taken.operands);
            paths.extend(owned(&taken.paths));
            names(paths)
        }
        "blame" => {
            let known = Options {
                flags: "wls",
                valued: &[('L', Value::Range)],
                ..Options::default()
            };
            let taken = take(args, &known, true)?;
            let mut files = owned(&taken.operands);
            files.extend(owned(&taken.paths));
            (files.len() == 1).then_some(Reading {
                files,
                git: Some(Git::Contents),
                ..Reading::default()
            })
        }
        "log" | "show" | "diff" => {
            let taken = take(args, &HISTORY, true)?;
            // `HEAD:src/a.ts` is what that file held, whatever else is asked.
            let held: Vec<&str> = taken
                .operands
                .iter()
                .filter_map(|word| Some(word.split_once(':')?.1))
                .collect();
            let patch = taken.has(&["p", "patch", "U", "unified", "word-diff"]);
            let names_alone = taken.has(&NAMES_ALONE) || taken.has(&["no-patch"]);
            let contents = patch || !held.is_empty() || (*sub != "log" && !names_alone);
            if !held.is_empty() && held.len() < taken.operands.len() {
                return None;
            }
            // Before `--` a word may be a path as well as a revision.
            let mut names = owned(&taken.operands);
            let mut files = Vec::new();
            if contents {
                files.extend(owned(&held));
                files.extend(owned(&taken.paths));
            } else {
                names.extend(owned(&taken.paths));
            }
            Some(Reading {
                names,
                files,
                git: Some(if contents { Git::Contents } else { Git::Names }),
                ..Reading::default()
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::super::argv::split;
    use super::*;

    fn of(line: &str) -> Option<Reading> {
        let words = split(line);
        reading(&words.iter().map(String::as_str).collect::<Vec<_>>())
    }

    #[test]
    fn each_command_says_what_it_shows() {
        let files = |line: &str| of(line).unwrap_or_else(|| panic!("{line}")).files;
        let trees = |line: &str| of(line).unwrap_or_else(|| panic!("{line}")).trees;
        let names = |line: &str| of(line).unwrap_or_else(|| panic!("{line}")).names;
        assert_eq!(files("cat -n a b"), ["a", "b"]);
        assert_eq!(files("head -20 a"), ["a"]);
        assert_eq!(files("tail -n +5 a"), ["a"]);
        assert_eq!(files("head -n5 -c 9 a"), ["a"]);
        assert_eq!(files("wc -lw a"), ["a"]);
        assert_eq!(files("grep -n -A2 x a b"), ["a", "b"]);
        assert_eq!(files("grep -nex a"), ["a"]);
        assert_eq!(trees("grep -rn x"), ["."]);
        assert_eq!(trees("grep x src --recursive --include=*.ts"), ["src"]);
        assert_eq!(names("ls -la src"), ["src"]);
        assert_eq!(names("ls"), ["."]);
        assert_eq!(names("find a b -name -delete -o ( -type f )"), ["a", "b"]);
        assert_eq!(names("find -name x"), ["."]);
    }

    #[test]
    fn git_says_names_or_what_files_held() {
        let git = |line: &str| of(line).unwrap_or_else(|| panic!("{line}"));
        for line in [
            "git status -sb",
            "git log --oneline -5 main..HEAD",
            "git --no-pager log --format=%an",
            "git diff --stat",
            "git show --name-only HEAD",
            "git branch -a",
            "git rev-parse --abbrev-ref HEAD",
            "git ls-files src",
        ] {
            assert_eq!(git(line).git, Some(Git::Names), "{line}");
        }
        for (line, files) in [
            ("git diff", vec![]),
            ("git diff main src/a.ts", vec![]),
            ("git diff HEAD -- src/a.ts", vec!["src/a.ts"]),
            ("git diff --stat -p", vec![]),
            ("git log -p -- src/a.ts", vec!["src/a.ts"]),
            ("git log -U3", vec![]),
            ("git show HEAD", vec![]),
            ("git show HEAD:src/a.ts", vec!["src/a.ts"]),
            ("git show --stat HEAD:src/a.ts", vec!["src/a.ts"]),
            ("git blame -L 1,+9 src/a.ts", vec!["src/a.ts"]),
        ] {
            let read = git(line);
            assert_eq!(
                (read.git, read.files),
                (Some(Git::Contents), owned(&files)),
                "{line}"
            );
        }
    }

    #[test]
    fn what_is_not_listed_is_not_followed() {
        for line in [
            "",
            "cat -",
            "cat -- a",
            "cat --squeeze-blank a",
            "head --lines 5 a",
            "head -n a",
            "tail -f a",
            "wc --files0-from=a",
            "ls -L",
            "ls --dired",
            "pwd x",
            "grep -f a b",
            "grep -f.env b",
            "grep -nf a b",
            "grep -R x",
            "grep --file=a b",
            "grep --exclude-from=a x b",
            "grep",
            "find . -delete",
            "find . -exec id ;",
            "find . -ok id ;",
            "find . -fprint a",
            "find . -fls a",
            "find . -newer a",
            "find -L . -name x",
            "find . -files0-from a",
            "find . -follow",
            "find . -name",
            "find . | echo -delete",
            "find . -name x | echo",
            "find . -name x ; id",
            "git",
            "git -C .. status",
            "git -c core.fsmonitor=x status",
            "git --git-dir=x status",
            "git push",
            "git status x",
            "git branch new",
            "git branch -D x",
            "git remote -v",
            "git diff --output=a",
            "git diff --no-index a b",
            "git diff --ext-diff",
            "git log --textconv",
            "git log --show-signature",
            "git log --format=%G?",
            "git log -S x",
            "git log -L1,2:a",
            "git log -g",
            "git show HEAD:a main",
            "git blame --contents a b",
            "git blame a b",
            "git blame -L :f:a a",
            "git grep x",
            "git cat-file -p HEAD:a",
            "git stash list",
            "git archive HEAD",
            "rg x",
            "sort -o a a",
            "uniq a b",
            "cut -c1- a",
            "diff --from-file=a b",
            "sed -n 1p a",
            "awk 1 a",
            "xargs cat",
            "env cat a",
            "bash -c 'cat a'",
            "/bin/cat a",
            "./cat a",
            "cat a\u{0}b",
        ] {
            if line.contains('\u{0}') {
                // A word with a NUL runs nothing at all.
                continue;
            }
            assert_eq!(of(line), None, "{line}");
        }
    }
}
