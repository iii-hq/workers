//! What a program runs of the words after it: a command (`env -u HOME x`,
//! `find … -exec x`), a line it hands to a shell (`sh -c '…'`, `eval`), or
//! what it is fed.

use super::is_iii;
use super::line::{SUBSTITUTE, Word};
use super::texts;

/// How far an option that is not seen as one may move a command.
const FEW: usize = 3;

/// A command that runs the command written after it.
struct Runner {
    name: &'static str,
    /// Its options that take the next word, by their letter and their name.
    letters: &'static str,
    names: &'static [&'static str],
    /// Words of its own before the command.
    operands: usize,
    /// A shell reads what follows, as one line.
    line: bool,
}

const fn runs(
    name: &'static str,
    letters: &'static str,
    names: &'static [&'static str],
    operands: usize,
) -> Runner {
    Runner {
        name,
        letters,
        names,
        operands,
        line: false,
    }
}

const fn lines(
    name: &'static str,
    letters: &'static str,
    names: &'static [&'static str],
    operands: usize,
) -> Runner {
    Runner {
        line: true,
        ..runs(name, letters, names, operands)
    }
}

const RUNNERS: &[Runner] = &[
    runs("builtin", "", &[], 0),
    runs("busybox", "", &[], 0),
    runs("caffeinate", "tw", &[], 0),
    runs("chronic", "", &[], 0),
    runs("chroot", "", &["userspec", "groups"], 1),
    runs("command", "", &[], 0),
    runs("doas", "uC", &[], 0),
    runs("env", "uC", &["unset", "chdir"], 0),
    runs("exec", "a", &[], 0),
    runs("flock", "wE", &["timeout", "wait", "conflict-exit-code"], 1),
    runs("function", "", &[], 1),
    runs("ionice", "cnpPu", &["class", "classdata"], 0),
    runs("nice", "n", &["adjustment"], 0),
    runs("nohup", "", &[], 0),
    runs("nsenter", "tSG", &["target", "setuid", "setgid"], 0),
    runs(
        "runuser",
        "ugG",
        &["user", "group", "supp-group", "shell"],
        0,
    ),
    runs("setsid", "", &[], 0),
    runs("stdbuf", "ioe", &["input", "output", "error"], 0),
    runs("strace", "aeEIoOpPsSuUXb", &["output", "trace"], 0),
    runs(
        "sudo",
        "aCcDghpRrTtUu",
        &[
            "user",
            "group",
            "host",
            "prompt",
            "chdir",
            "chroot",
            "close-from",
            "role",
            "type",
            "other-user",
            "command-timeout",
        ],
        0,
    ),
    runs("systemd-inhibit", "", &["what", "who", "why", "mode"], 0),
    runs("systemd-run", "EHMpu", &["unit", "property", "setenv"], 0),
    runs("taskset", "", &[], 1),
    runs("time", "fo", &["format", "output"], 0),
    runs("timeout", "ks", &["signal", "kill-after"], 1),
    runs("unshare", "", &[], 0),
    runs(
        "xargs",
        "adEILnPs",
        &[
            "arg-file",
            "delimiter",
            "max-args",
            "max-procs",
            "max-chars",
            "process-slot-var",
        ],
        0,
    ),
    lines("eval", "", &[], 0),
    lines("parallel", "jSaP", &["jobs", "sshlogin", "arg-file"], 0),
    lines("ssh", "BbcDEeFIiJLlmOoPpQRSWw", &[], 1),
    lines("trap", "", &[], 0),
    lines("watch", "nq", &["interval", "equexit"], 0),
];

const SHELLS: [&str; 8] = ["sh", "bash", "zsh", "dash", "ash", "ksh", "mksh", "fish"];

#[derive(Debug)]
pub enum Runs {
    Nothing,
    /// Something whose name only the shell knows.
    Unnamed,
    /// What it reads: here-documents, here-strings, a pipe.
    Fed,
    /// Commands, and the words that are in none of them.
    Commands {
        own: Vec<Word>,
        commands: Vec<Vec<Word>>,
    },
    /// A line for a shell, and the words that are not in it.
    Line {
        own: Vec<Word>,
        line: String,
    },
}

/// What `name` runs of its `args`.
pub fn what_it_runs(name: &str, args: &[Word]) -> Runs {
    if SHELLS.contains(&name) {
        return shell(args);
    }
    let line = |own: &[Word], line: String| {
        let own = own.to_vec();
        Runs::Line { own, line }
    };
    let lines = texts::lines(name, args);
    if !lines.is_empty() {
        return line(args, lines.join("\n"));
    }
    match name {
        "su" if moves(args, &[]) => return Runs::Unnamed,
        "su" => {
            let commands = (0..args.len()).filter_map(|at| handed(&args[at..]));
            let commands: Vec<&str> = commands.collect();
            return match commands.is_empty() {
                true => Runs::Fed,
                false => line(args, commands.join("\n")),
            };
        }
        // The words after the script are its own.
        "." | "source" => return args.first().map_or(Runs::Nothing, script),
        "command"
            if args
                .first()
                .is_some_and(|arg| ["-v", "-V"].contains(&&*arg.text)) =>
        {
            return Runs::Nothing;
        }
        "alias" => {
            let values = args.iter().filter_map(|word| word.text.split_once('='));
            let values: Vec<&str> = values.map(|(_, value)| value).collect();
            return line(args, values.join("\n"));
        }
        // `find $X`: its `-exec` may be in there.
        "find"
            if args
                .iter()
                .any(|word| word.splits && word.text.contains('$')) =>
        {
            return Runs::Unnamed;
        }
        "find" => return find(args),
        _ => {}
    }
    let Some(runner) = RUNNERS.iter().find(|runner| runner.name == name) else {
        return Runs::Nothing;
    };
    let mut rest = args;
    // An option this table doesn't know may take the next word: what stands
    // after that one is looked at as well.
    let mut unsure = Vec::new();
    let mut operands = runner.operands;
    while let Some((word, after)) = rest.split_first() {
        let option = word.text.strip_prefix('-').filter(|name| !name.is_empty());
        match option {
            Some("-") => {
                rest = after;
                if operands == 0 {
                    break;
                }
            }
            // `env -S 'x y' z` is `env x y z`.
            Some(option) if name == "env" && splits(option).is_some() => {
                if moves(args, rest) {
                    return Runs::Unnamed;
                }
                let after = after.iter().map(|word| word.text.as_str());
                let words: Vec<&str> = splits(option).into_iter().chain(after).collect();
                // It parts words at these too, where a shell doesn't.
                let words = words.join(" ").replace(['\u{b}', '\u{c}', '\r'], " ");
                // Some run what follows by itself.
                return line(args, format!("env {words}"));
            }
            // `flock file -c '…'`, `runuser user -c '…'`.
            Some(_) if ["flock", "runuser"].contains(&name) && handed(rest).is_some() => {
                return match moves(args, rest) {
                    true => Runs::Unnamed,
                    false => line(args, handed(rest).unwrap_or_default().to_string()),
                };
            }
            Some(option) => {
                let takes_next = match option.strip_prefix('-') {
                    // Its first letters will do.
                    Some(long) => runner.names.iter().any(|name| name.starts_with(long)),
                    // The last letter of a cluster: `-n1` has its value.
                    None => {
                        let first = option.find(|c| runner.letters.contains(c));
                        first.is_some_and(|at| at + 1 == option.len())
                    }
                };
                rest = after;
                if takes_next {
                    rest = after.get(1..).unwrap_or_default();
                } else if !option.contains('=') && after.len() > 1 {
                    unsure = vec![&after[1..]];
                }
            }
            // Whatever stands before the `=`, but zsh's `=x`.
            None if ["env", "sudo"].contains(&name)
                && word.text.contains('=')
                && !(word.hidden && word.text.starts_with('=')) =>
            {
                rest = after;
            }
            None if operands > 0 => {
                operands -= 1;
                rest = after;
            }
            None => break,
        }
    }
    if moves(args, rest) {
        return Runs::Unnamed;
    }
    let own = &args[..args.len() - rest.len()];
    unsure.retain(|words| is_iii(&words[0].text));
    let commands = unsure.into_iter().chain([rest]).map(<[Word]>::to_vec);
    let mut commands: Vec<Vec<Word>> = commands.collect();
    if ["xargs", "parallel"].contains(&name) {
        let mark = mark(own);
        commands.iter_mut().for_each(|words| fill(words, mark));
    }
    if runner.line {
        return match commands.pop() {
            Some(rest) if !rest.is_empty() => {
                let words: Vec<&str> = rest.iter().map(|word| word.text.as_str()).collect();
                line(own, words.join(" "))
            }
            _ => Runs::Fed,
        };
    }
    let own = own.to_vec();
    Runs::Commands { own, commands }
}

/// The commands of `find … -exec x {} \;`.
fn find(args: &[Word]) -> Runs {
    let runs = |word: &Word| ["-exec", "-execdir", "-ok", "-okdir"].contains(&&*word.text);
    let ends = |at: &usize| match args[*at].text.as_str() {
        ";" => true,
        "+" => args[*at - 1].text == "{}",
        _ => false,
    };
    let (mut own, mut commands) = (Vec::new(), Vec::new());
    let mut rest = 0;
    while let Some(at) = (rest..args.len()).find(|at| runs(&args[*at])) {
        let end = (at + 1..args.len()).find(ends).unwrap_or(args.len());
        own.extend_from_slice(&args[rest..at]);
        commands.push(args[at + 1..end].to_vec());
        rest = end;
    }
    own.extend_from_slice(&args[rest..]);
    match commands.is_empty() {
        true => Runs::Nothing,
        false => Runs::Commands { own, commands },
    }
}

/// A file a shell takes its commands from.
fn script(word: &Word) -> Runs {
    match word {
        word if word.splits || may_be_an_option(word) => Runs::Unnamed,
        // What it is fed.
        word if ["/dev/", "/proc/"]
            .iter()
            .any(|way| word.text.starts_with(way)) =>
        {
            Runs::Fed
        }
        // What a script does is not on this line.
        _ => Runs::Nothing,
    }
}

/// What `xargs -I` puts what it reads in the place of.
fn mark(options: &[Word]) -> Option<&str> {
    let mut words = options.iter();
    while let Some(word) = words.next() {
        let text = word.text.as_str();
        if let Some(mark) = text.strip_prefix("--replace") {
            return Some(mark.strip_prefix('=').unwrap_or("{}"));
        }
        let cluster = text.strip_prefix('-').filter(|text| !text.starts_with('-'));
        let Some((_, mark)) = cluster.and_then(|text| text.split_once(['I', 'i'])) else {
            continue;
        };
        return match mark {
            "" if text.ends_with('I') => words.next().map(|word| word.text.as_str()),
            "" => Some("{}"),
            mark => Some(mark),
        };
    }
    None
}

/// Put what `xargs` reads in `words`: in the place of its `mark`, or at the end.
fn fill(words: &mut Vec<Word>, mark: Option<&str>) {
    let Some(mark) = mark.filter(|mark| !mark.is_empty()) else {
        if !words.is_empty() {
            let mut read = Word::default();
            read.hide(SUBSTITUTE);
            words.push(read);
        }
        return;
    };
    for word in words.iter_mut().filter(|word| word.text.contains(mark)) {
        word.text = word.text.replace(mark, SUBSTITUTE);
        word.hidden = true;
    }
}

/// The line that `args` hand to a shell with their first word, an option of
/// `su`, `runuser` or `flock`: `-c line`, `-lc line`, `-cline`, `--command=line`.
fn handed(args: &[Word]) -> Option<&str> {
    let (word, after) = args.split_first()?;
    let next = || Some(after.first()?.text.as_str());
    let option = word.text.strip_prefix('-')?;
    let Some(long) = option.strip_prefix('-') else {
        let (_, line) = option.split_once('c')?;
        return if line.is_empty() { next() } else { Some(line) };
    };
    let (name, line) = match long.split_once('=') {
        Some((name, line)) => (name, Some(line)),
        None => (long, None),
    };
    // `--co` may be another's.
    let named = |full: &str| name.len() > 2 && full.starts_with(name);
    let named = named("command") || named("session-command");
    named.then(|| line.or_else(next))?
}

/// Whether the command `rest` begins with, of `args`, may begin elsewhere: a
/// word before it is several, or an option.
fn moves(args: &[Word], rest: &[Word]) -> bool {
    let named = |word: &Word| word.hidden && may_be_iii(&word.text) || is_iii(&word.text);
    let before = &args[..args.len() - rest.len()];
    let mut hidden = before.iter().enumerate().filter(|(_, word)| word.hidden);
    hidden.any(|(at, word)| {
        word.splits || may_be_an_option(word) && args[at + 1..].iter().take(FEW).any(named)
    })
}

/// Whether the shell may make `iii` of a hidden word: not of `*.rs`.
fn may_be_iii(text: &str) -> bool {
    let end = text.rsplit(['*', '?', ']', ')']).next().unwrap_or(text);
    text.contains(['$', '{', '=']) || "iii".ends_with(end)
}

/// `"$X"` may be `-c`; `"$DIR/run.sh"` is a file.
fn may_be_an_option(word: &Word) -> bool {
    word.hidden && word.text.starts_with('$') && !word.text.contains('/')
}

/// What `env -S` and `--split-string` hold, of an option without its first `-`.
fn splits(option: &str) -> Option<&str> {
    match option.strip_prefix('-') {
        Some(long) => {
            let (name, text) = long.split_once('=').unwrap_or((long, ""));
            "split-string".starts_with(name).then_some(text)
        }
        None => option.split_once('S').map(|(_, text)| text),
    }
}

/// `sh [options] -c line`, `sh script`, or `sh` that reads.
fn shell(all: &[Word]) -> Runs {
    let mut takes_line = false;
    let mut args = all.iter();
    while let Some(word) = args.next() {
        let Some(option) = word.text.strip_prefix(['-', '+']) else {
            return match takes_line {
                true => {
                    let at = all.len() - args.len();
                    let own = [&all[..at - 1], &all[at..]].concat();
                    let line = word.text.clone();
                    Runs::Line { own, line }
                }
                // It may be the `-c` itself.
                false => script(word),
            };
        };
        match option.strip_prefix('-') {
            Some("rcfile" | "init-file") => _ = args.next(),
            Some(long) => {
                if let Some(text) = long.strip_prefix("command=") {
                    let (own, line) = (all.to_vec(), text.to_string());
                    return Runs::Line { own, line };
                }
                takes_line |= long == "command";
            }
            None => {
                takes_line |= option.contains('c');
                if option.ends_with(['o', 'O']) {
                    args.next();
                }
            }
        }
    }
    Runs::Fed
}
