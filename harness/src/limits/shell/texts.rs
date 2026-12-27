//! The programs that only read or write the text they are given: what it says
//! of iii runs nothing. A commit message, a search and a page of a manual are
//! of these, and a person asked about each would stop reading the cards. And
//! what of a text may run iii once it is given to any other program.

use super::line::{Word, is_assignment, program};
use super::{CALLS, SUBCOMMANDS, subcommands};

/// By name. Those of a shell are here too: they run nothing either.
const ONLY_TEXT: &str = ": [ [[ base64 basename break case cat cd chmod chown cksum cmp column comm \
    continue cp cut date df diff dirname du echo egrep exit expand false fgrep \
    file find fmt fold for grep head hexdump hostname id join jq kill ln ls \
    mapfile md5sum mkdir mktemp mv nl nproc od paste popd printenv printf pushd \
    pwd read readarray readlink realpath return rev rg rm rmdir select seq \
    sha256sum shasum shift sleep sort stat strings tac tail tee test touch tr tree \
    true type uname unexpand uniq unset wait wc which whoami";
/// Of git's subcommands. What a repository's own hooks and settings run is not
/// on the line.
const GIT: &str = "add apply blame branch cat-file checkout cherry-pick commit describe diff \
    fetch for-each-ref grep log ls-files ls-remote ls-tree merge merge-base mv \
    notes pull push reflog reset restore rev-list rev-parse rm shortlog show \
    show-ref stash status switch tag worktree";
const GH: &str = "api auth gist issue label pr project release run search status workflow";
/// Where they are found by a path. A `./grep` is a script of somebody's.
const FOLDERS: [&str; 5] = [
    "",
    "/bin/",
    "/usr/bin/",
    "/usr/local/bin/",
    "/opt/homebrew/bin/",
];

/// Their options that run a program: the long name, of which the first letters
/// will do, and the letter.
const RUN: [(&str, &str, Option<char>); 15] = [
    ("rg", "pre", None),
    ("rg", "hostname-bin", None),
    // Of ugrep, which Claude Code's shell may have under this name.
    ("grep", "filter", None),
    ("grep", "pager", None),
    ("grep", "view", None),
    ("sort", "compress-program", None),
    ("git grep", "open-files-in-pager", Some('O')),
    ("git push", "exec", None),
    ("git push", "receive-pack", None),
    ("git fetch", "upload-pack", None),
    ("git pull", "upload-pack", None),
    ("git ls-remote", "upload-pack", None),
    ("git ls-remote", "exec", None),
    ("mapfile", "", Some('C')),
    ("readarray", "", Some('C')),
];
/// Those whose value a shell may work out as a number, and run what is written
/// in an index: `[ 'a[$(x)]' -eq 0 ]`.
const COUNT: &str = "[ [[ break continue exit kill mapfile popd printf pushd read readarray return \
    shift test unset wait";
/// Those that put what they read somewhere another command finds it.
const KEEP: [&str; 9] = [
    "cp",
    "for",
    "git apply",
    "mapfile",
    "read",
    "readarray",
    "select",
    "tee",
    "uniq",
];

fn is_one_of(list: &str, name: &str) -> bool {
    list.split_whitespace().any(|it| it == name)
}

/// The program, with its subcommand where that says what it does. `None`: it
/// can't be told, or an option before it changes that.
fn named(name: &str, args: &[Word]) -> Option<String> {
    let subcommand = match name {
        "git" => git(args)?.0,
        "gh" => gh(args)?,
        _ => return Some(name.to_string()),
    };
    Some(format!("{name} {subcommand}"))
}

/// The subcommand of git, and the lines that the settings before it may run.
fn git(args: &[Word]) -> Option<(&str, Vec<&str>)> {
    let mut lines = Vec::new();
    let mut args = args.iter().map(|word| (word.text.as_str(), word.hidden));
    while let Some((word, hidden)) = args.next() {
        match word {
            "-C" | "--git-dir" | "--work-tree" => _ = args.next(),
            "-c" => lines.extend(args.next().and_then(|(setting, _)| runs(setting))),
            "--no-pager" | "-P" | "--no-optional-locks" => {}
            _ if word.starts_with("--git-dir=") || word.starts_with("--work-tree=") => {}
            _ if word.starts_with('-') || hidden => return None,
            _ => return Some((word, lines)),
        }
    }
    None
}

fn gh(args: &[Word]) -> Option<&str> {
    let mut args = args.iter().map(|word| word.text.as_str());
    loop {
        match args.next()? {
            "-R" | "--repo" => _ = args.next(),
            word if word.starts_with("--repo=") => {}
            word => return Some(word),
        }
    }
}

/// What a setting of git (`key=value`) may run.
fn runs(setting: &str) -> Option<&str> {
    const PLAIN: [&str; 5] = [
        "user.",
        "color.",
        "advice.",
        "core.quotepath",
        "commit.gpgsign",
    ];
    let (key, value) = setting.split_once('=')?;
    let key = key.to_ascii_lowercase();
    let plain = PLAIN.iter().any(|plain| key.starts_with(plain))
        || key == "core.pager" && ["", "cat"].contains(&value);
    (!plain).then(|| value.trim_start_matches('!'))
}

/// The lines that options of a program of these have it run.
pub fn lines(name: &str, args: &[Word]) -> Vec<String> {
    let settings = match name {
        "git" => git(args).map(|(_, lines)| lines).unwrap_or_default(),
        _ => Vec::new(),
    };
    let mut lines: Vec<String> = settings.into_iter().map(str::to_string).collect();
    let name = named(name, args).unwrap_or_default();
    let options = RUN.iter().filter(|(program, ..)| *program == name);
    let options: Vec<_> = options.collect();
    for (at, word) in args.iter().enumerate().filter(|_| !options.is_empty()) {
        let Some(option) = word.text.strip_prefix('-') else {
            continue;
        };
        let (long, value) = option.split_once('=').unwrap_or((option, ""));
        for (_, full, letter) in &options {
            let named = long
                .strip_prefix('-')
                .is_some_and(|long| !long.is_empty() && full.starts_with(long));
            let value = match letter.and_then(|letter| option.split_once(letter)) {
                _ if named => value,
                Some((_, value)) => value,
                None => continue,
            };
            let next = args.get(at + 1).map(|word| word.text.as_str());
            let value = Some(value).filter(|value| !value.is_empty());
            lines.extend(value.or(next).map(str::to_string));
        }
    }
    lines
}

/// Whether the command that `words` are, from the one that names it, runs
/// nothing of what it is given. One whose options do is not asked about here:
/// see [`lines`].
pub fn only(words: &[Word]) -> bool {
    let Some((name, args)) = words.split_first() else {
        return true;
    };
    let program = program(&name.text);
    let folder = &name.text[..name.text.len() - program.len()];
    if name.hidden || !FOLDERS.contains(&folder) || words.iter().any(|word| word.acts) {
        return false;
    }
    let listed = match program {
        "git" => git(args).is_some_and(|(subcommand, _)| is_one_of(GIT, subcommand)),
        "gh" => gh(args).is_some_and(|subcommand| is_one_of(GH, subcommand)),
        _ => is_one_of(ONLY_TEXT, program),
    };
    listed && !(is_one_of(COUNT, program) && counts(program, args))
}

/// Whether a word that a shell works out as a number may run what is in it.
fn counts(program: &str, args: &[Word]) -> bool {
    let args = match (program, args) {
        // The words of a format that asks for none are texts.
        ("printf", [format, args @ ..]) if format.text.starts_with('-') => return !args.is_empty(),
        ("printf", [format, args @ ..]) => {
            let format = (!format.hidden).then(|| format.text.replace("%%", ""));
            let texts = |format: String| {
                let mut asked = format.split('%').skip(1);
                asked.all(|asked| asked.starts_with(['s', 'b', 'q']))
            };
            if format.is_some_and(texts) {
                return false;
            }
            args
        }
        (_, args) => args,
    };
    args.iter()
        .any(|word| word.text.contains("$(") || word.text.contains('`'))
}

/// Whether what a command of these reads or is given can be read back later.
pub fn keeps(words: &[Word]) -> bool {
    let Some((name, args)) = words.split_first() else {
        return false;
    };
    let program = program(&name.text);
    let to_a_file = |word: &Word| {
        let option = word.text.strip_prefix('-').unwrap_or_default();
        option.starts_with("-output")
            || program == "sort" && option.contains('o')
            || program == "find" && (option.starts_with("fprint") || option == "fls")
    };
    named(program, args).is_some_and(|name| KEEP.contains(&name.as_str()))
        || args.iter().any(to_a_file)
}

/// Whether an assignment has programs run others: an editor, a pager, where
/// they are looked for.
pub fn redirects_programs(word: &Word) -> bool {
    const ENDS: [&str; 7] = [
        "EDITOR", "PAGER", "BROWSER", "SHELL", "PATH", "VISUAL", "ENV",
    ];
    const STARTS: [&str; 8] = [
        "GIT_", "GH_", "LD_", "DYLD_", "LESS", "BASH_", "ZDOTDIR", "RIPGREP_",
    ];
    let (name, value) = word.text.split_once('=').unwrap_or((&word.text, ""));
    let name = name.trim_end_matches('+');
    is_assignment(&word.text)
        && !["", "cat"].contains(&value)
        && (ENDS.iter().any(|end| name.ends_with(end))
            || STARTS.iter().any(|start| name.starts_with(start)))
}

/// How many words after `iii` are looked at for its subcommand.
const FAR: usize = 16;

/// `text` as a program that runs it, or some of it, may read it: without its
/// backslashes, and with `\n` and the like for what `printf` and most languages
/// make of them.
pub fn as_run(text: &str) -> [String; 2] {
    [false, true].map(|escapes| unescaped(text, escapes))
}

/// Whether what a program runs of `text` may be iii: `iii`, whatever is glued
/// before it, and a subcommand after it; or a call, under any name.
pub fn may_run_iii(text: &str) -> bool {
    let text = text.replace(['\'', '"'], "");
    let is_word = |c: char| c.is_alphanumeric() || "_-./:=@~".contains(c);
    let mut rest = text.as_str();
    while let Some(start) = rest.find(is_word) {
        let run = &rest[start..];
        let (word, after) = run.split_at(run.find(|c| !is_word(c)).unwrap_or(run.len()));
        rest = after;
        // `*.iii` is a file's ending.
        let word = word.to_ascii_lowercase();
        let named = word
            .strip_suffix("iii")
            .is_some_and(|it| !it.ends_with('.'));
        if named && a_subcommand_follows(after) {
            return true;
        }
    }
    let mut words = parts(&text).peekable();
    while let Some(word) = words.next() {
        let call = CALLS[..2].contains(&word);
        if call && words.peek().is_some_and(|next| next.contains("::")) {
            return true;
        }
    }
    false
}

fn a_subcommand_follows(after: &str) -> bool {
    let words = || parts(after).take(FAR);
    // An option's value may be several words here.
    let optioned = words().next().is_some_and(|word| word.starts_with('-'));
    let mut read = 0;
    let first = subcommands(words().inspect(|_| read += 1)).any(may_be_a_subcommand);
    first || read == FAR || optioned && words().any(may_be_a_subcommand)
}

/// Whether `word` is one, or a shell or the program may make one of it: not of
/// `*.rs`.
fn may_be_a_subcommand(word: &str) -> bool {
    const UNKNOWN: [char; 7] = ['$', '*', '?', '[', '{', '`', '%'];
    let word = match word.starts_with('`') {
        true => word,
        false => word.trim_end_matches(['.', ':', '`']),
    };
    let mut known = CALLS.iter().chain(&SUBCOMMANDS);
    let Some(from) = word.find(UNKNOWN) else {
        return known.any(|it| *it == word);
    };
    let to = word.rfind(UNKNOWN).unwrap_or(from);
    let end = word[to..].strip_prefix(['*', '?']).unwrap_or_default();
    known.any(|it| it.starts_with(&word[..from]) && it.ends_with(end))
}

/// The words of `text`, whatever parts them in the language it is in; the
/// name of a key that `tmux send-keys` types is none.
fn parts(text: &str) -> impl Iterator<Item = &str> {
    let is_part = |c: char| c.is_alphanumeric() || "$*?[{`%=:-".contains(c);
    let parts = text.split(|c: char| c.is_whitespace() || ",;()|&<>]}+".contains(c));
    parts.filter(move |word| word.contains(is_part) && *word != "Space")
}

/// `text` without its backslashes. `escapes`: they may say a character.
fn unescaped(text: &str, escapes: bool) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match (c, chars.peek()) {
            // The line goes on.
            ('\\', Some('\n')) => {
                chars.next();
                out.push(' ');
            }
            ('\\', Some('n' | 'r')) if escapes => {
                chars.next();
                out.push('\n');
            }
            ('\\', Some('t' | 'f' | 'v')) if escapes => {
                chars.next();
                out.push(' ');
            }
            // One more letter that is not written out.
            ('\\', Some('x' | 'u' | 'U' | '0'..='7')) if escapes => out.push('%'),
            ('\\', _) => {}
            _ => out.push(c),
        }
    }
    out
}
