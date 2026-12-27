//! The commands that only list: names, sizes, counts and dates, never what a
//! file holds. With each, the options it may have.
//!
//! An option is allowed only if it is listed here, under exactly this name (a
//! shortened long option is not). Left out on purpose: options that run,
//! delete or write (`find -exec`, `-delete`, `-fprint`), take their work from
//! a file (`wc --files0-from`) or follow links (`ls -L`).
//!
//! The same line has to mean the same on Linux, macOS and the BSDs, whose
//! programs read options differently. So options come first (after a path, some
//! take one for a file's name), and a value that stands as a word of its own
//! must not look like a path to somewhere else.
//!
//! Not on the list: whatever shows what is in a file (`cat`, `grep`, `head`,
//! `diff`, `sort`, also `file` and checksums), `git` (with some options it does
//! more than list), `env` (it prints the worker's environment), `tree` (it reads
//! its options in a way of its own), `test` (some shells calculate its
//! operands), `which` (it looks through the whole machine).

use super::{Folder, Why};

/// What stands beside a command's options.
#[derive(Clone, Copy)]
enum Operands {
    /// Nothing.
    None,
    /// Text the command never opens.
    Text,
    /// At most this many paths, inside the chat's folder.
    Paths(usize),
}

struct Command {
    name: &'static str,
    /// Short options without a value.
    short: &'static str,
    /// Short options with one: the rest of the word, else the next word.
    short_value: &'static str,
    long: &'static [&'static str],
    /// Long options as `--name=value`.
    long_value: &'static [&'static str],
    operands: Operands,
}

const ANY: usize = usize::MAX;

const fn command(name: &'static str, short: &'static str, operands: Operands) -> Command {
    Command {
        name,
        short,
        short_value: "",
        long: &[],
        long_value: &[],
        operands,
    }
}

const COMMANDS: &[Command] = &[
    Command {
        long: &[
            "all",
            "almost-all",
            "classify",
            "directory",
            "group-directories-first",
            "human-readable",
            "inode",
            "recursive",
            "reverse",
            "size",
        ],
        long_value: &["color", "format", "sort", "time", "time-style"],
        ..command("ls", "1aAcCdfFghiklmnopqrRsStuUx", Operands::Paths(ANY))
    },
    Command {
        long: &["bytes", "chars", "lines", "words"],
        ..command("wc", "clmw", Operands::Paths(ANY))
    },
    Command {
        short_value: "d",
        long: &["all", "human-readable", "summarize", "total"],
        long_value: &["max-depth"],
        ..command("du", "achksm", Operands::Paths(ANY))
    },
    Command {
        short_value: "c",
        long_value: &["format", "printf"],
        ..command("stat", "", Operands::Paths(ANY))
    },
    command("basename", "", Operands::Text),
    command("dirname", "", Operands::Text),
    command("pwd", "LP", Operands::None),
    command("true", "", Operands::None),
    command("false", "", Operands::None),
    command("whoami", "", Operands::None),
    command("uname", "amnprsv", Operands::None),
];

/// `Ok` when `argv` is known to only list.
pub(super) fn judge(argv: &[String], folder: Folder<'_>) -> Result<(), Why> {
    let Some((program, args)) = argv.split_first() else {
        return Err(Why::Unread("the call has no command"));
    };
    match program.as_str() {
        // It prints what it is given, whatever that looks like.
        "echo" => Ok(()),
        "find" => find(args, folder),
        "date" => match args {
            [] => Ok(()),
            // Any other argument sets the clock. A number in the format is a
            // width, which can be of any size.
            [format]
                if format.starts_with('+') && !format.contains(|c: char| c.is_ascii_digit()) =>
            {
                Ok(())
            }
            [first, ..] => Err(refuse("date", first)),
        },
        name => match COMMANDS.iter().find(|command| command.name == name) {
            Some(command) => command.judge(args, folder),
            None => Err(Why::Program(clip(program))),
        },
    }
}

impl Command {
    /// `stat`'s values are formats, where a number is a width of any size, as
    /// in `date`'s.
    fn takes_value(&self, value: &str) -> bool {
        self.name != "stat" || !value.contains(|c: char| c.is_ascii_digit())
    }

    fn judge(&self, args: &[String], folder: Folder<'_>) -> Result<(), Why> {
        let mut operands: Vec<&str> = Vec::new();
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            if arg.starts_with('-') && arg != "-" && !operands.is_empty() {
                return Err(refuse(self.name, arg));
            }
            if arg == "--" {
                operands.extend(args.by_ref().map(String::as_str));
            } else if let Some(long) = arg.strip_prefix("--") {
                let known = match long.split_once('=') {
                    Some((name, value)) => {
                        self.long_value.contains(&name) && self.takes_value(value)
                    }
                    None => self.long.contains(&long),
                };
                if !known {
                    return Err(refuse(self.name, arg));
                }
            } else if let Some(cluster) = arg.strip_prefix('-').filter(|c| !c.is_empty()) {
                for (at, option) in cluster.char_indices() {
                    if self.short_value.contains(option) {
                        // Its value is the rest of the word, else the next one.
                        let value: &str = match &cluster[at + option.len_utf8()..] {
                            "" => args.next().ok_or_else(|| refuse(self.name, arg))?,
                            rest => rest,
                        };
                        if leads_elsewhere(folder, value) || !self.takes_value(value) {
                            return Err(refuse(self.name, value));
                        }
                        break;
                    }
                    if !self.short.contains(option) {
                        return Err(refuse(self.name, arg));
                    }
                }
            } else {
                operands.push(arg);
            }
        }
        let most = match self.operands {
            Operands::Text => return Ok(()),
            Operands::None => 0,
            Operands::Paths(most) => most,
        };
        if let Some(extra) = operands.get(most) {
            return Err(refuse(self.name, extra));
        }
        operands
            .iter()
            .try_for_each(|path| inside(folder, self.name, path))
    }
}

/// Whether an option's value, taken for a path, would lead out of the chat's
/// folder: another build of the program may take it for one.
fn leads_elsewhere(folder: Folder<'_>, value: &str) -> bool {
    (value.contains('/') || value.starts_with('~') || value == "..") && !folder.holds(value)
}

/// `find`: paths first, then tests. Its actions run, delete or write, so only
/// tests and the two that print names are here.
fn find(args: &[String], folder: Folder<'_>) -> Result<(), Why> {
    const PLAIN: &[&str] = &[
        "-print", "-print0", "-prune", "-empty", "-a", "-o", "-not", "-xdev", "!", "(", ")",
    ];
    const WITH_VALUE: &[&str] = &[
        "-name",
        "-iname",
        "-path",
        "-ipath",
        "-type",
        "-maxdepth",
        "-mindepth",
        "-size",
        "-mtime",
        "-mmin",
    ];
    let starts_tests = |arg: &String| arg.starts_with(['-', '!', '(']);
    let tests = args.iter().position(starts_tests).unwrap_or(args.len());
    let (paths, tests) = args.split_at(tests);
    paths
        .iter()
        .try_for_each(|path| inside(folder, "find", path))?;
    let mut tests = tests.iter();
    while let Some(test) = tests.next() {
        let known = PLAIN.contains(&test.as_str())
            || (WITH_VALUE.contains(&test.as_str()) && tests.next().is_some());
        if !known {
            return Err(refuse("find", test));
        }
    }
    Ok(())
}

fn inside(folder: Folder<'_>, program: &str, path: &str) -> Result<(), Why> {
    if folder.holds(path) {
        return Ok(());
    }
    Err(Why::Path {
        program: program.to_string(),
        path: clip(path),
    })
}

fn refuse(program: &str, argument: &str) -> Why {
    Why::Argument {
        program: program.to_string(),
        argument: clip(argument),
    }
}

/// A part of the command, short enough to name.
fn clip(part: &str) -> String {
    const LONGEST: usize = 60;
    if part.chars().count() <= LONGEST {
        return part.to_string();
    }
    let kept: String = part.chars().take(LONGEST - 1).collect();
    format!("{kept}…")
}
