//! The commands that only read, and what each one shows: the short list of
//! what a conversation runs without a rule and without a question.
//!
//! A command is here with the options it may have, by name. An option that is
//! not listed, a form this does not follow, another program: no answer, and
//! the person is asked. Nothing here writes, runs a program it is given,
//! reads a list of files from a file, follows links while it walks, or
//! reaches the network.
//!
//! Some of them read settings that name a program (`rg`'s `--pre`, git's
//! many, [`super::git`]): these run with the options that turn that off,
//! [`Reading::argv`], and not as they were written.

use std::sync::LazyLock;

use super::cost::{are_light_for_git, are_light_patterns, is_simple_filter};
use super::git::{ALWAYS, Named, forced};

/// What a command shows of the files it names.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reading {
    /// Of these only names, sizes and dates.
    pub names: Vec<String>,
    /// What is in these files.
    pub files: Vec<String>,
    /// What is in every file under these folders, or in these files.
    pub trees: Vec<String>,
    pub git: Option<Git>,
    pub kind: Kind,
    /// What it may leave out of `trees`.
    pub leaves_out: LeavesOut,
    /// The command as it runs, but git's: the program with its options, which
    /// come first (macOS's `cat`, `stat`, `sed` and others take what follows
    /// the first file for files, whatever it looks like)...
    pub head: Vec<String>,
    /// ...and, after what it leaves out, the rest.
    pub tail: Vec<String>,
}

/// What Claude Code has a tool of its own for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Other,
    /// `Grep`.
    Search,
    /// `Glob`.
    List,
}

/// How a command is told to leave files out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LeavesOut {
    #[default]
    Nothing,
    /// `grep`: by the name alone, of a file or a folder.
    Grep,
    /// `diff`: by the name alone.
    Diff,
    /// `rg`: by the end of the path.
    Ripgrep,
}

/// A git command, in its parts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Git {
    pub sub: String,
    pub options: Vec<String>,
    /// Before `--`: revisions, or paths as well.
    pub words: Vec<String>,
    /// After `--`.
    pub paths: Vec<Named>,
    /// `HEAD:src/a.ts`: the paths, as each revision has them.
    pub held: Vec<String>,
    pub shows: Shows,
    /// It speaks of the whole repository, wherever it runs.
    pub whole: bool,
}

/// What a git command shows of the repository.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Shows {
    /// Names, messages and numbers.
    #[default]
    Names,
    /// What files hold, or held at some time.
    Contents,
}

impl Git {
    /// The command as it runs, with `words` and `paths` in place of its own.
    pub fn argv(&self, words: &[String], paths: &[String]) -> Vec<String> {
        let mut out = vec!["git".to_string()];
        out.extend(ALWAYS.map(String::from));
        out.push(self.sub.clone());
        let forced = forced(&self.sub);
        out.extend(forced.iter().map(|option| option.to_string()));
        out.extend(self.options.iter().cloned());
        out.extend(words.iter().cloned());
        if !paths.is_empty() {
            // `blame` takes one path, which is no pattern there.
            out.push("--".into());
            out.extend(paths.iter().cloned());
        }
        out
    }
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
    /// Of these the ones whose value may be the next word.
    apart: &'static [&'static str],
    /// `-5`.
    number: bool,
    /// Its patterns are read by the C library ([`are_light_for_git`]).
    git_patterns: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Value {
    Text,
    Number,
    /// `10,20`, `10,+5`.
    Range,
    /// What is looked for ([`are_light_patterns`]).
    Pattern,
    /// How git writes a commit ([`FORMAT`]).
    Format,
    /// One of these words.
    Of(&'static [&'static str]),
}

/// A text in which every `%` is of a known kind, wherever git starts to
/// read. `%G?`, also as `%+G?` or `%-GK`, runs gpg; of `%%G?` git may read
/// the second `%` with what follows. A wide column is as much memory.
static FORMAT: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(concat!(
        r"^(?:[^%]|%[-+ ]?(?:[HhTtPpDdSsefbBmn]|[ac][nNeElLdDrRtiIsh]",
        r"|x[0-9a-fA-F]{2}|C(?:red|green|blue|reset|\([a-zA-Z0-9#, ]*\))",
        r"|[<>]{1,2}\|?\([0-9]{1,3}(?:, ?[lm]?trunc)?\)))*$",
    ))
    .expect("static pattern")
});

fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit())
}

impl Value {
    fn takes(self, value: &str) -> bool {
        match self {
            Value::Text | Value::Pattern => true,
            Value::Number => digits(value.strip_prefix('+').unwrap_or(value)),
            Value::Range => value.split_once(',').is_some_and(|(from, to)| {
                digits(from) && digits(to.strip_prefix('+').unwrap_or(to))
            }),
            Value::Format => FORMAT.is_match(value) && is_known_format(value),
            Value::Of(words) => words.contains(&value),
        }
    }
}

/// Without a `%` it is a name, and one that is not git's own is a setting.
fn is_known_format(value: &str) -> bool {
    const OWN: [&str; 7] = [
        "oneline",
        "short",
        "medium",
        "full",
        "fuller",
        "reference",
        "raw",
    ];
    let text = ["format:", "tformat:"].iter().any(|t| value.starts_with(t));
    value.is_empty() || text || value.contains('%') || OWN.contains(&value)
}

struct Taken<'a> {
    /// The options, by letter or name.
    options: Vec<String>,
    /// The words they were given in, and whether each is an option and not
    /// the value of the one before.
    said: Vec<(&'a str, bool)>,
    operands: Vec<&'a str>,
    /// Those after `--`.
    paths: Vec<&'a str>,
    /// What its options look for.
    patterns: Vec<&'a str>,
}

impl Taken<'_> {
    fn has(&self, names: &[&str]) -> bool {
        self.options.iter().any(|o| names.contains(&o.as_str()))
    }

    /// The words of its options, but those options that are in `more`. (A
    /// value stays, whatever it says: without it, the next word would be it.)
    fn own(&self, more: &[&str]) -> Vec<String> {
        let own = self.said.iter();
        own.filter(|(word, option)| !(*option && more.contains(word)))
            .map(|(word, _)| word.to_string())
            .collect()
    }

    /// `program` with its options, and then the rest.
    fn as_it_runs(&self, program: &str) -> Reading {
        Reading {
            head: self.head(program, &[]),
            tail: owned(&self.operands),
            ..Reading::default()
        }
    }

    /// `program` with `more` and its own options.
    fn head(&self, program: &str, more: &[&str]) -> Vec<String> {
        [vec![program.to_string()], owned(more), self.own(more)].concat()
    }
}

/// `args` by `known`; none when one is not in it. `--` is git's alone.
fn take<'a>(args: &[&'a str], known: &Options, dashes: bool) -> Option<Taken<'a>> {
    let mut out = Taken {
        options: Vec::new(),
        said: Vec::new(),
        operands: Vec::new(),
        paths: Vec::new(),
        patterns: Vec::new(),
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
            out.said.push((*arg, true));
            let (name, value) = match name.split_once('=') {
                Some((name, value)) => (name, Some(value)),
                None if known.apart.contains(&name) => {
                    let value = args.next()?;
                    out.said.push((*value, false));
                    (name, Some(*value))
                }
                None => (name, None),
            };
            match value {
                Some(value) => {
                    let (_, takes) = known.long_valued.iter().find(|(n, _)| *n == name)?;
                    takes.takes(value).then_some(())?;
                    out.patterns
                        .extend((*takes == Value::Pattern).then_some(value));
                }
                None => known.long.contains(&name).then_some(())?,
            }
            out.options.push(name.to_string());
            continue;
        }
        let Some(letters) = arg.strip_prefix('-') else {
            out.operands.push(arg);
            continue;
        };
        if letters.is_empty() {
            return None;
        }
        out.said.push((*arg, true));
        if known.number && digits(letters) {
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
            let value = if rest.is_empty() {
                let value = args.next()?;
                out.said.push((*value, false));
                value
            } else {
                rest
            };
            takes.takes(value).then_some(())?;
            out.patterns
                .extend((*takes == Value::Pattern).then_some(value));
            out.options.push(letter.to_string());
            break;
        }
    }
    light(&out.patterns, known.git_patterns).then_some(out)
}

fn light(patterns: &[&str], git: bool) -> bool {
    match git {
        true => are_light_for_git(patterns),
        false => are_light_patterns(patterns),
    }
}

/// The words after the first, which is what is looked for.
fn after_pattern<'a, 'w>(words: &'w [&'a str], git: bool) -> Option<&'w [&'a str]> {
    let (pattern, rest) = words.split_first()?;
    light(&[*pattern], git).then_some(rest)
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

/// `--color=…` changes how a text looks.
const COLOR: Value = Value::Of(&["never", "auto", "always"]);

/// What `argv` shows, when it is one of the commands that only read.
pub fn reading(argv: &[&str]) -> Option<Reading> {
    let (program, args) = argv.split_first()?;
    let mut reading = shown(program, args)?;
    if reading.head.is_empty() {
        reading.head = owned(argv);
    }
    Some(reading)
}

fn shown(program: &str, args: &[&str]) -> Option<Reading> {
    let files = |known: &Options| {
        let taken = take(args, known, false)?;
        Some(Reading {
            files: owned(&taken.operands),
            ..taken.as_it_runs(program)
        })
    };
    let names = |known: &Options| {
        let taken = take(args, known, false)?;
        Some(Reading {
            names: or_here(&taken.operands),
            ..taken.as_it_runs(program)
        })
    };
    match program {
        "echo" => Some(Reading::default()),
        "pwd" => args.is_empty().then(Reading::default),
        "date" => date(args),
        "ls" => {
            let known = Options {
                flags: "1aAlhtrSRFdgGnopsi",
                long: &[
                    "all",
                    "almost-all",
                    "color",
                    "directory",
                    "group-directories-first",
                    "human-readable",
                    "inode",
                    "recursive",
                    "reverse",
                    "size",
                ],
                long_valued: &[("color", COLOR)],
                ..Options::default()
            };
            Some(Reading {
                kind: Kind::List,
                ..names(&known)?
            })
        }
        "stat" => names(&Options {
            flags: "Lt",
            valued: &[('c', Value::Text)],
            long: &["dereference", "terse"],
            long_valued: &[("format", Value::Text), ("printf", Value::Text)],
            ..Options::default()
        }),
        "du" => names(&Options {
            flags: "abchkmsx",
            valued: &[('d', Value::Number)],
            long: &[
                "all",
                "apparent-size",
                "bytes",
                "human-readable",
                "one-file-system",
                "summarize",
                "total",
            ],
            long_valued: &[("max-depth", Value::Number), ("exclude", Value::Text)],
            ..Options::default()
        }),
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
        // Not `-o`, `-T` or `--compress-program`.
        "sort" => files(&Options {
            flags: "bdfghinMrRsuVcCmz",
            valued: &[('k', Value::Text), ('t', Value::Text)],
            long: &[
                "check",
                "general-numeric-sort",
                "human-numeric-sort",
                "ignore-case",
                "numeric-sort",
                "reverse",
                "stable",
                "unique",
                "version-sort",
            ],
            long_valued: &[("key", Value::Text), ("field-separator", Value::Text)],
            ..Options::default()
        }),
        "sed" => sed(args),
        "jq" => jq(args),
        "diff" => diff(args),
        "grep" => grep(args),
        "rg" => ripgrep(args),
        "find" => find(args),
        "git" => git(args),
        _ => None,
    }
}

/// The time now, or of the words after `-d`: a word without a `+` would set
/// the clock, and `-f` prints what a file holds.
fn date(args: &[&str]) -> Option<Reading> {
    let known = Options {
        flags: "uR",
        valued: &[('d', Value::Text)],
        long: &["utc", "universal", "rfc-email", "iso-8601"],
        long_valued: &[
            ("date", Value::Text),
            ("iso-8601", Value::Text),
            ("rfc-3339", Value::Text),
        ],
        ..Options::default()
    };
    let taken = take(args, &known, false)?;
    let formats = taken.operands.iter().all(|word| word.starts_with('+'));
    formats.then(|| taken.as_it_runs("date"))
}

/// `sed -n 10,20p`: another script may write or run something.
fn sed(args: &[&str]) -> Option<Reading> {
    let known = Options {
        flags: "nE",
        valued: &[('e', Value::Text)],
        ..Options::default()
    };
    let taken = take(args, &known, false)?;
    let mut operands = &taken.operands[..];
    let mut scripts = Vec::new();
    if taken.has(&["e"]) {
        // Only the words after an `-e` of its own: `-ne`, `-e1p` are not read.
        let mut said = taken.said.iter().map(|(word, _)| *word);
        while let Some(word) = said.next() {
            match word {
                "-e" => scripts.push(said.next()?),
                "-n" | "-E" => {}
                _ => return None,
            }
        }
    } else {
        let (script, rest) = operands.split_first()?;
        scripts.push(*script);
        operands = rest;
    }
    let line = |at: &str| digits(at) || at == "$";
    let prints = |script: &&str| {
        script.split(';').all(|part| {
            let Some(lines) = part.trim().strip_suffix('p') else {
                return false;
            };
            match lines.split_once(',') {
                Some((from, to)) => line(from) && line(to.strip_prefix('+').unwrap_or(to)),
                None => line(lines),
            }
        })
    };
    (taken.has(&["n"]) && scripts.iter().all(prints)).then(|| Reading {
        files: owned(operands),
        ..taken.as_it_runs("sed")
    })
}

fn jq(args: &[&str]) -> Option<Reading> {
    let known = Options {
        flags: "acCehjMnrRsS",
        long: &[
            "ascii-output",
            "color-output",
            "compact-output",
            "exit-status",
            "join-output",
            "monochrome-output",
            "null-input",
            "raw-input",
            "raw-output",
            "slurp",
            "sort-keys",
            "tab",
        ],
        ..Options::default()
    };
    let taken = take(args, &known, false)?;
    let (filter, files) = taken.operands.split_first()?;
    is_simple_filter(filter).then(|| Reading {
        files: owned(files),
        ..taken.as_it_runs("jq")
    })
}

fn diff(args: &[&str]) -> Option<Reading> {
    let known = Options {
        flags: "abBdEiNpqrstTuwyZ",
        valued: &[
            ('C', Value::Number),
            ('I', Value::Pattern),
            ('U', Value::Number),
            ('W', Value::Number),
            ('x', Value::Text),
        ],
        long: &[
            "brief",
            "color",
            "ignore-all-space",
            "ignore-blank-lines",
            "ignore-case",
            "ignore-space-change",
            "minimal",
            "new-file",
            "no-dereference",
            "recursive",
            "report-identical-files",
            "side-by-side",
            "suppress-common-lines",
            "text",
            "unified",
        ],
        long_valued: &[
            ("color", COLOR),
            ("exclude", Value::Text),
            ("unified", Value::Number),
            ("width", Value::Number),
        ],
        git_patterns: true,
        ..Options::default()
    };
    let taken = take(args, &known, false)?;
    (taken.operands.len() == 2).then_some(())?;
    if !taken.has(&["r", "recursive"]) {
        return Some(Reading {
            files: owned(&taken.operands),
            ..taken.as_it_runs("diff")
        });
    }
    Some(Reading {
        trees: owned(&taken.operands),
        leaves_out: LeavesOut::Diff,
        // It would follow the links it meets.
        head: taken.head("diff", &["--no-dereference"]),
        tail: owned(&taken.operands),
        ..Reading::default()
    })
}

fn grep(args: &[&str]) -> Option<Reading> {
    let known = Options {
        flags: "nilcvwxoqsEFGPHhrIaL",
        valued: &[
            ('A', Value::Number),
            ('B', Value::Number),
            ('C', Value::Number),
            ('m', Value::Number),
            ('e', Value::Pattern),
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
            "color",
        ],
        long_valued: &[
            ("include", Value::Text),
            ("exclude", Value::Text),
            ("exclude-dir", Value::Text),
            ("regexp", Value::Pattern),
            ("max-count", Value::Number),
            ("context", Value::Number),
            ("after-context", Value::Number),
            ("before-context", Value::Number),
            ("color", COLOR),
        ],
        apart: &["include", "exclude", "exclude-dir", "regexp", "max-count"],
        number: true,
        ..Options::default()
    };
    let taken = take(args, &known, false)?;
    let mut operands = &taken.operands[..];
    if !taken.has(&["e", "regexp"]) {
        operands = after_pattern(operands, false)?;
    }
    let mut reading = Reading {
        kind: Kind::Search,
        ..taken.as_it_runs("grep")
    };
    if taken.has(&["r", "recursive"]) {
        reading.trees = or_here(operands);
        reading.leaves_out = LeavesOut::Grep;
    } else {
        reading.files = owned(operands);
    }
    Some(reading)
}

/// Not `--pre`, `--hostname-bin` or `-z`, which run programs, `-f`, or `-L`.
fn ripgrep(args: &[&str]) -> Option<Reading> {
    let known = Options {
        flags: "0acFHiIlnNopPqsSuUvwx.",
        valued: &[
            ('A', Value::Number),
            ('B', Value::Number),
            ('C', Value::Number),
            ('d', Value::Number),
            ('e', Value::Pattern),
            ('E', Value::Text),
            ('g', Value::Text),
            ('j', THREADS),
            ('m', Value::Number),
            ('M', Value::Number),
            ('r', Value::Text),
            ('t', Value::Text),
            ('T', Value::Text),
        ],
        long: &[
            "case-sensitive",
            "column",
            "count",
            "count-matches",
            "crlf",
            "files",
            "files-with-matches",
            "files-without-match",
            "fixed-strings",
            "heading",
            "hidden",
            "ignore-case",
            "invert-match",
            "json",
            "line-number",
            "line-regexp",
            "multiline",
            "multiline-dotall",
            "no-config",
            "no-filename",
            "no-heading",
            "no-ignore",
            "no-ignore-vcs",
            "no-line-number",
            "no-messages",
            "null",
            "only-matching",
            "pcre2",
            "pretty",
            "quiet",
            "smart-case",
            "stats",
            "text",
            "trim",
            "unrestricted",
            "vimgrep",
            "with-filename",
            "word-regexp",
        ],
        long_valued: RIPGREP_VALUED,
        apart: &[
            "after-context",
            "before-context",
            "color",
            "context",
            "encoding",
            "glob",
            "iglob",
            "max-columns",
            "max-count",
            "max-depth",
            "max-filesize",
            "regexp",
            "replace",
            "sort",
            "sortr",
            "threads",
            "type",
            "type-not",
        ],
        ..Options::default()
    };
    let taken = take(args, &known, false)?;
    let mut operands = &taken.operands[..];
    let lists = taken.has(&["files"]);
    if !lists && !taken.has(&["e", "regexp"]) {
        operands = after_pattern(operands, false)?;
    }
    let mut reading = Reading {
        // Its settings (`RIPGREP_CONFIG_PATH`) may name a program.
        head: taken.head("rg", &["--no-config"]),
        tail: owned(&taken.operands),
        ..Reading::default()
    };
    if lists {
        reading.kind = Kind::List;
        reading.names = or_here(operands);
    } else {
        reading.kind = Kind::Search;
        reading.trees = or_here(operands);
        reading.leaves_out = LeavesOut::Ripgrep;
    }
    Some(reading)
}

/// Each has a stack of its own.
const THREADS: Value = Value::Of(&["0", "1", "2", "4", "8"]);

const RIPGREP_VALUED: &[(&str, Value)] = &[
    ("after-context", Value::Number),
    ("before-context", Value::Number),
    ("color", Value::Of(&["never", "auto", "always", "ansi"])),
    ("context", Value::Number),
    ("encoding", Value::Text),
    ("glob", Value::Text),
    ("iglob", Value::Text),
    ("max-columns", Value::Number),
    ("max-count", Value::Number),
    ("max-depth", Value::Number),
    ("max-filesize", Value::Text),
    ("regexp", Value::Pattern),
    ("replace", Value::Text),
    ("sort", Value::Text),
    ("sortr", Value::Text),
    ("threads", THREADS),
    ("type", Value::Text),
    ("type-not", Value::Text),
];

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
        kind: Kind::List,
        ..Reading::default()
    })
}

/// Options that make `log`, `show` and `diff` say names or numbers alone.
const NAMES_ALONE: [&str; 7] = [
    "stat",
    "shortstat",
    "numstat",
    "name-only",
    "name-status",
    "summary",
    "compact-summary",
];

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
        "summary",
        "compact-summary",
        "oneline",
        "graph",
        "all",
        "branches",
        "remotes",
        "tags",
        "decorate",
        "no-decorate",
        "abbrev-commit",
        "no-merges",
        "merges",
        "first-parent",
        "reverse",
        "topo-order",
        "date-order",
        "cached",
        "staged",
        "no-color",
        "no-ext-diff",
        "no-textconv",
        "no-renames",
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
        ("author", Value::Pattern),
        ("grep", Value::Pattern),
        ("date", Value::Text),
        ("format", Value::Format),
        ("pretty", Value::Format),
        ("color", Value::Text),
        ("diff-filter", Value::Text),
        ("submodule", Value::Of(&["short"])),
        ("ignore-submodules", Value::Of(&["dirty"])),
    ],
    apart: &[],
    number: true,
    git_patterns: true,
};

fn git(args: &[&str]) -> Option<Reading> {
    // As this tells it to run, or as people write it.
    let args = match args.get(..ALWAYS.len()) {
        Some(always) if always == ALWAYS => &args[ALWAYS.len()..],
        _ if args.first() == Some(&"--no-pager") => &args[1..],
        _ => args,
    };
    let (sub, args) = args.split_first()?;
    let git = |taken: &Taken<'_>, shows: Shows| {
        let paths: Option<Vec<Named>> = taken.paths.iter().map(|path| Named::of(path)).collect();
        Some(Git {
            sub: sub.to_string(),
            options: taken.own(forced(sub)),
            words: owned(&taken.operands),
            paths: paths?,
            shows,
            ..Git::default()
        })
    };
    let plain = |known: &Options, dashes: bool| {
        let taken = take(args, known, dashes)?;
        git(&taken, Shows::Names)
    };
    let mut kind = Kind::Other;
    let git = match *sub {
        "status" => {
            let known = Options {
                flags: "sb",
                long: &["short", "branch", "porcelain", "ignored", "long"],
                long_valued: &[
                    ("porcelain", Value::Of(&["v1", "v2", "1", "2"])),
                    ("untracked-files", Value::Of(&["no", "normal", "all"])),
                    ("ignore-submodules", Value::Of(&["dirty"])),
                ],
                ..Options::default()
            };
            const UNTRACKED: [&str; 3] = ["-uno", "-unormal", "-uall"];
            let (untracked, args): (Vec<&str>, Vec<&str>) =
                args.iter().partition(|arg| UNTRACKED.contains(arg));
            let mut git = git(&take(&args, &known, false)?, Shows::Names)?;
            git.options.extend(owned(&untracked));
            git.whole = true;
            git.words.is_empty().then_some(git)?
        }
        "branch" => {
            let known = Options {
                flags: "arv",
                long: &[
                    "all",
                    "remotes",
                    "list",
                    "show-current",
                    "verbose",
                    "merged",
                    "no-merged",
                ],
                // `signature` would run gpg.
                long_valued: &[(
                    "sort",
                    Value::Of(&[
                        "refname",
                        "-refname",
                        "committerdate",
                        "-committerdate",
                        "authordate",
                        "-authordate",
                        "creatordate",
                        "-creatordate",
                    ]),
                )],
                ..Options::default()
            };
            // A name would make a branch.
            plain(&known, false).filter(|git| git.words.is_empty())?
        }
        // A word more would change them, or ask another computer.
        "remote" => {
            let known = Options {
                flags: "v",
                long: &["verbose"],
                ..Options::default()
            };
            plain(&known, false).filter(|git| git.words.is_empty())?
        }
        "rev-parse" => {
            let known = Options {
                long: &[
                    "show-toplevel",
                    "show-prefix",
                    "git-dir",
                    "abbrev-ref",
                    "short",
                    "is-inside-work-tree",
                    "verify",
                ],
                ..Options::default()
            };
            let mut git = plain(&known, false)?;
            git.held = held(&git.words)?;
            git
        }
        "ls-files" => {
            kind = Kind::List;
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
            plain(&known, true)?
        }
        "blame" => {
            let known = Options {
                flags: "wls",
                valued: &[('L', Value::Range)],
                long: &["no-textconv"],
                ..Options::default()
            };
            let mut git = git(&take(args, &known, true)?, Shows::Contents)?;
            // One file, and nothing that could be a revision or its id.
            if git.paths.is_empty() {
                git.paths = vec![Named::of(git.words.first()?)?];
                git.words.remove(0);
            }
            (git.words.is_empty() && git.paths.len() == 1).then_some(git)?
        }
        "grep" => {
            kind = Kind::Search;
            search(&take(args, &GIT_GREP, true)?, &git)?
        }
        "log" | "show" | "diff" => {
            let taken = take(args, &HISTORY, true)?;
            let mut git = git(&taken, Shows::Names)?;
            git.held = held(&git.words)?;
            let patch = taken.has(&["p", "patch", "U", "unified", "word-diff"]);
            let names_alone = taken.has(&NAMES_ALONE) || taken.has(&["no-patch"]);
            if patch || !git.held.is_empty() || (*sub != "log" && !names_alone) {
                git.shows = Shows::Contents;
            }
            git.whole = git.held.is_empty()
                && git.paths.is_empty()
                && (*sub != "log" || patch || names_alone);
            git
        }
        _ => return None,
    };
    Some(Reading {
        // Before `--` a word may be a path as well as a revision.
        names: git.words.clone(),
        kind,
        git: Some(git),
        ..Reading::default()
    })
}

/// The paths of `words` like `HEAD:src/a.ts`: what that file held, or its id
/// there, whatever else is asked. None: some are, and some are not, or a
/// second `:` (`:0:src/a.ts`) leaves in doubt where the path starts.
fn held(words: &[String]) -> Option<Vec<String>> {
    let held: Vec<&str> = words
        .iter()
        .filter_map(|word| Some(word.split_once(':')?.1))
        .collect();
    (held.is_empty() || held.len() == words.len()).then_some(())?;
    (!held.iter().any(|path| path.contains(':'))).then(|| owned(&held))
}

/// Not `-O`, `-f`, `--no-index` or `--untracked`.
const GIT_GREP: Options = Options {
    flags: "acEFGhHiIlLnoPqvwW",
    valued: &[
        ('A', Value::Number),
        ('B', Value::Number),
        ('C', Value::Number),
        ('e', Value::Pattern),
        ('m', Value::Number),
    ],
    long: &[
        "break",
        "count",
        "extended-regexp",
        "files-with-matches",
        "files-without-match",
        "fixed-strings",
        "function-context",
        "heading",
        "ignore-case",
        "invert-match",
        "line-number",
        "name-only",
        "no-color",
        "no-recurse-submodules",
        "no-textconv",
        "only-matching",
        "perl-regexp",
        "show-function",
        "word-regexp",
    ],
    long_valued: &[
        ("after-context", Value::Number),
        ("before-context", Value::Number),
        ("context", Value::Number),
        ("max-count", Value::Number),
        ("max-depth", Value::Number),
    ],
    apart: &[],
    number: true,
    git_patterns: true,
};

/// `git grep`: its pattern goes with an `-e`, so that every word left is a
/// path or a revision.
fn search(taken: &Taken<'_>, git: &dyn Fn(&Taken<'_>, Shows) -> Option<Git>) -> Option<Git> {
    let mut git = git(taken, Shows::Contents)?;
    if !taken.has(&["e"]) {
        after_pattern(&taken.operands, true)?;
        let pattern = git.words.remove(0);
        git.options.extend(["-e".to_string(), pattern]);
    }
    Some(git)
}

#[cfg(test)]
mod tests {
    use super::super::argv::split;
    use super::super::git::{ALWAYS, Named};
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
    fn each_new_command_says_what_it_shows_too() {
        let of = |line: &str| of(line).unwrap_or_else(|| panic!("{line}"));
        for (line, files) in [
            ("sed -n 1,5p a b", vec!["a", "b"]),
            ("sed -n -e 1p -e '7,$p' a", vec!["a"]),
            ("sed -n '1p;4,+2p' a", vec!["a"]),
            ("sort -rn -k2 a", vec!["a"]),
            ("sort -t , --key=2 a", vec!["a"]),
            ("jq . a.json", vec!["a.json"]),
            ("jq -r '.a[] | .b' a.json", vec!["a.json"]),
            ("jq -s length a.json b.json", vec!["a.json", "b.json"]),
            ("diff -u a b", vec!["a", "b"]),
        ] {
            assert_eq!(of(line).files, files, "{line}");
        }
        for (line, names) in [
            ("stat -c %s a", vec!["a"]),
            ("du -sh src", vec!["src"]),
            ("du", vec!["."]),
            ("ls --color=never -la src", vec!["src"]),
            ("rg --files src", vec!["src"]),
        ] {
            assert_eq!(of(line).names, names, "{line}");
        }
        for (line, trees) in [
            ("rg x", vec!["."]),
            ("rg -n --type rust -g '!a' x src b", vec!["src", "b"]),
            ("rg -e x src", vec!["src"]),
            ("diff -r a b", vec!["a", "b"]),
        ] {
            assert_eq!(of(line).trees, trees, "{line}");
        }
        for line in ["date", "date -u +%F", "date -d yesterday +%s"] {
            assert_eq!(of(line).names, Vec::<String>::new(), "{line}");
        }
    }

    // Prevents: a program that a settings file names, run by a read.
    #[test]
    fn a_command_with_settings_runs_without_them() {
        let head = |line: &str| of(line).unwrap().head;
        assert_eq!(head("rg -n x src"), ["rg", "--no-config", "-n"]);
        assert_eq!(head("rg -n --no-config x"), ["rg", "--no-config", "-n"]);
        assert_eq!(head("diff -r a b"), ["diff", "--no-dereference", "-r"]);
        assert_eq!(of("rg -n x src").unwrap().tail, ["x", "src"]);
        assert_eq!(head("cat a -n"), ["cat", "-n"]);
        let git = |line: &str| of(line).unwrap().git.unwrap();
        let runs = |line: &str| git(line).argv(&[], &[]).join(" ");
        let always = ALWAYS.join(" ");
        assert_eq!(
            runs("git status -s"),
            format!("git {always} status --ignore-submodules=dirty -s")
        );
        assert_eq!(runs("git branch -a"), format!("git {always} branch -a"));
        for line in ["git diff -p", "git log -3", "git show"] {
            assert!(
                runs(line).contains(" --no-ext-diff --no-textconv "),
                "{line}"
            );
        }
        assert!(runs("git blame a").contains(" blame --no-textconv"));
        assert!(runs("git grep -n x").ends_with(" --no-recurse-submodules -n -e x"));
        // What it makes of a command, it makes of it again.
        for line in [
            "git status -s",
            "git diff --stat",
            "git grep x",
            "git log -2",
        ] {
            let again: Vec<String> = git(line).argv(&[], &[]);
            let words: Vec<&str> = again.iter().map(String::as_str).collect();
            let twice = reading(&words).unwrap_or_else(|| panic!("{words:?}"));
            assert_eq!(twice.git.unwrap().argv(&[], &[]), again, "{line}");
        }
    }

    #[test]
    fn git_says_names_or_what_files_held() {
        let git = |line: &str| of(line).and_then(|read| read.git);
        let git = |line: &str| git(line).unwrap_or_else(|| panic!("{line}"));
        for line in [
            "git status -sb",
            "git status --porcelain=v2 --untracked-files=no",
            "git log --oneline -5 main..HEAD",
            "git --no-pager log --format=%an",
            "git diff --stat",
            "git show --name-only HEAD",
            "git branch -a",
            "git branch -vv --sort=-committerdate",
            "git remote -v",
            "git rev-parse --abbrev-ref HEAD",
            "git ls-files src",
        ] {
            assert_eq!(git(line).shows, Shows::Names, "{line}");
        }
        for (line, named) in [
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
            ("git grep x", vec![]),
            ("git grep -n -e x -- src", vec!["src"]),
        ] {
            let git = git(line);
            let paths = git.paths.iter().map(|path| match path {
                Named::Here(path) => path.clone(),
                path => panic!("{line} {path:?}"),
            });
            let all: Vec<String> = git.held.iter().cloned().chain(paths).collect();
            assert_eq!((git.shows, all), (Shows::Contents, owned(&named)), "{line}");
        }
        // The id of what it held.
        assert_eq!(git("git rev-parse HEAD:src/a.ts").held, ["src/a.ts"]);
        assert_eq!(git("git rev-parse HEAD @{u}").held, Vec::<String>::new());
        for (line, whole) in [
            ("git status", true),
            ("git diff", true),
            ("git log --stat", true),
            ("git show HEAD", true),
            ("git log", false),
            ("git branch", false),
            ("git diff -- a", false),
            ("git show HEAD:a", false),
        ] {
            assert_eq!(git(line).whole, whole, "{line}");
        }
    }

    // Prevents: a commit written with what gpg says of it: git runs the
    // program that its settings name.
    #[test]
    fn a_commit_is_written_in_a_known_way() {
        let log = |format: &str| reading(&["git", "log", format]).is_some();
        for format in [
            "",
            "oneline",
            "fuller",
            "format:",
            "%h %an %s",
            "format:%C(auto)%h%Creset %C(bold blue)<%an>%Creset%n%+b",
            "tformat:%<(12,trunc)%an|%>|(80)%ad%x09%aI %cr %(",
        ] {
            let good = !format.ends_with("%(");
            assert_eq!(log(&format!("--format={format}")), good, "{format}");
            assert_eq!(log(&format!("--pretty={format}")), good, "{format}");
        }
        for format in [
            "mine",
            "onelin",
            "%G?",
            "%GK",
            "%+G?",
            "%-GK",
            "% GS",
            "format:%h %+GG",
            "tformat:%<(9)%G?",
            "%<(9)%C(red)%%G?",
            "%%G?",
            "%-%G?",
            "%x4G?",
            "%C(%G?)",
            "%",
            "%h %",
            "%(describe)",
            "%(trailers:key=%G?)",
            "%w(9,%G?)",
            "%<(999999999)%an",
            "\n%G?",
        ] {
            assert!(!log(&format!("--format={format}")), "{format}");
            assert!(!log(&format!("--pretty={format}")), "{format}");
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
            "git show :0:.env",
            "git rev-parse HEAD:a main",
            "git blame --contents a b",
            "git blame a b",
            "git blame -L :f:a a",
            "git cat-file -p HEAD:a",
            "git stash list",
            "git archive HEAD",
            "sort -o a a",
            "sort --output=a a",
            "sort -T /tmp a",
            "sort --compress-program=./x a",
            "sort --files0-from=a",
            "uniq a b",
            "sed 1p a",
            "sed -n w.env a",
            "sed -n '1w a' a",
            "sed -n '1e id' a",
            "sed -n '1,5p;w a' a",
            "sed -n -i 1p a",
            "sed -ne '1w a' a",
            "sed -n -f a b",
            "sed -n -s 1p a",
            "jq -f a b",
            "jq --rawfile a b . c",
            "jq --slurpfile a b . c",
            "jq -L a . b",
            "jq env",
            "jq -n [range(1e9)]",
            "grep -E (a{99}){99} a",
            "grep -r -e a -e (a{99}){99} a",
            "grep --regexp=(a{99}){99} a",
            "rg (a{99}){99}",
            "rg -e (a{99}){99}",
            "rg --regexp (a{99}){99}",
            "rg -j 999 x",
            "rg --threads=999 x",
            "diff -I (a{99}){99} a b",
            "git grep -E (a{99}){99}",
            "git grep -E a.{20}b",
            "git grep -e a.{20}b",
            "git log --grep=a.{20}b",
            "git log --author=a.{20}b",
            "diff -I a.{20}b a b",
            "git grep -e (a{99}){99}",
            "git log --grep=(a{99}){99}",
            "git log --author=(a{99}){99}",
            "jq -n $ENV.HOME",
            "jq -n 'import \"a\" as $a; $a'",
            "jq",
            "date 01010101",
            "date -s now",
            "date --set=now",
            "date -f a",
            "date --file=a",
            "date -r a",
            "stat --cached=never a",
            "du --files0-from=a",
            "du -X a",
            "du -L",
            "diff a",
            "diff a b c",
            "diff -l a b",
            "diff --to-file=a b",
            "diff -X a b c",
            "diff - a",
            "rg --pre ./x y",
            "rg --pre=./x y",
            "rg --pre-glob '*' y",
            "rg --hostname-bin=./x y",
            "rg -z x",
            "rg --search-zip x",
            "rg -L x",
            "rg --follow x",
            "rg -f a b",
            "rg --file=a b",
            "rg --ignore-file=a b",
            "rg",
            "git remote show origin",
            "git remote add a b",
            "git remote -v update",
            "git grep -O x",
            "git grep -Oless x",
            "git grep --open-files-in-pager=x y",
            "git grep -f a",
            "git grep --no-index x",
            "git grep --untracked x",
            "git grep --textconv x",
            "git grep --recurse-submodules x",
            "git grep",
            "git status -v",
            "git status --ignore-submodules=none",
            "git diff --submodule=diff",
            "git branch --format=%(signature)",
            "git diff -- :/a",
            "git diff -- ':(icase)a'",
            "git log -- ':!a'",
            "cut -c1- a",
            "diff --from-file=a b",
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
