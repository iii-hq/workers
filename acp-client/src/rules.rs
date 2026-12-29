//! The person's own command rules in Codex (`rules/*.rules` of its folder, of
//! the machine's and of the project's): a command that one of them allows runs
//! outside the sandbox with no request, so nothing would ask about the iii
//! functions it calls (`limits.rs`). Codex keeps one when the person picks
//! "don't ask again for commands that start with …" on a card in a terminal.
//!
//! Its app-server can't leave them out of a session: `--ignore-rules` is of
//! `codex exec` alone, and a permission profile that keeps such a command in
//! the sandbox takes the network from those the person allows as well. So the
//! worker reads them: with one that allows iii, or a program that runs
//! whatever it is given, it doesn't say that it holds a conversation to its
//! limits. A file it can't read, or make sense of, counts as one that does.
//!
//! A rule for another program changes nothing. What `cargo test` or a script
//! of theirs runs by itself is for the person to know, as on a card.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// Characters of a rule in the sentence about it.
const MAX_WORDS: usize = 60;
/// Prefixes that one rule with alternatives stands for.
const MAX_PREFIXES: usize = 256;

/// Where Codex keeps its settings, and the skills it gets beside its own. The
/// default names none, so a test never reads the person's.
#[derive(Debug, Clone, Default)]
pub struct Folders {
    /// Its own (`~/.codex`), for a turn on no other account.
    pub own: Option<PathBuf>,
    /// The machine's.
    pub system: Option<PathBuf>,
    /// Claude Code's skills (`~/.claude/skills`).
    pub claude_skills: Option<PathBuf>,
}

impl Folders {
    pub fn of_this_user() -> Self {
        let system = match std::env::var_os("ProgramData") {
            Some(data) if cfg!(windows) => Path::new(&data).join("OpenAI").join("Codex"),
            _ => PathBuf::from("/etc/codex"),
        };
        let home = std::env::home_dir();
        Self {
            own: home.as_ref().map(|home| home.join(".codex")),
            system: Some(system),
            claude_skills: home.map(|home| home.join(".claude").join("skills")),
        }
    }

    /// Why nothing holds a conversation to its limits, for the person: the
    /// first rule that lets a command which calls iii run with no request.
    /// `account` is the folder of the account it runs on, when that is not
    /// Codex's own; `cwd` where it runs.
    ///
    /// A project's rules count whether or not Codex trusts the project, and
    /// from any folder above `cwd`: what the top of a project is, is a setting.
    pub fn lifted(&self, account: Option<&Path>, cwd: Option<&Path>) -> Option<String> {
        let system = self.system.as_deref();
        let own = account.or(self.own.as_deref());
        let settings = [system, own].into_iter().flatten();
        // It may be a link to elsewhere.
        let real = cwd.and_then(|cwd| cwd.canonicalize().ok());
        let above = [cwd, real.as_deref()].into_iter().flatten();
        let above = above.flat_map(Path::ancestors).map(|at| at.join(".codex"));
        let mut folders = settings.map(Path::to_path_buf).chain(above);
        folders.find_map(|folder| self.of(&folder))
    }

    /// [`Self::lifted`] by the rules in `folder`.
    fn of(&self, folder: &Path) -> Option<String> {
        let folder = folder.join("rules");
        let files = match std::fs::read_dir(&folder) {
            Ok(entries) => entries
                .map(|entry| entry.map(|entry| entry.path()))
                .collect(),
            Err(error) => Err(error),
        };
        let mut files: Vec<PathBuf> = match files {
            Ok(files) => files,
            Err(error)
                if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) =>
            {
                return None;
            }
            Err(_) => return Some(self.unread(&folder, None)),
        };
        files.retain(|file| file.extension().is_some_and(|it| it == "rules") && !file.is_dir());
        files.sort();
        files.iter().find_map(|file| {
            let Ok(text) = std::fs::read_to_string(file) else {
                return Some(self.unread(file, None));
            };
            let rules = match allowed(&text) {
                Ok(rules) => rules,
                Err(line) => return Some(self.unread(file, Some(line))),
            };
            rules.iter().find_map(|(line, prefix)| {
                let words = prefix.iter().map(String::as_str).collect::<Vec<_>>();
                let what = match lets(&words)? {
                    Lets::Iii => "lets it call functions",
                    Lets::Anything => "may let it run any command",
                };
                Some(format!(
                    "Your Codex rule \"{}\" ({}, line {line}) {what} without asking.",
                    clipped(&words.join(" ")),
                    self.shown(file)
                ))
            })
        })
    }

    fn unread(&self, path: &Path, line: Option<usize>) -> String {
        let line = line.map_or(String::new(), |line| format!(" (line {line})"));
        format!(
            "Codex's rules in {}{line} can't be read here, so they may let it run commands without asking.",
            self.shown(path)
        )
    }

    /// `path` as the person writes it.
    fn shown(&self, path: &Path) -> String {
        let home = self.own.as_deref().and_then(Path::parent);
        match home.and_then(|home| path.strip_prefix(home).ok()) {
            Some(rest) => format!("~/{}", rest.display()),
            None => path.display().to_string(),
        }
    }
}

fn clipped(words: &str) -> String {
    let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
    match words.char_indices().nth(MAX_WORDS) {
        Some((at, _)) => format!("{}…", words[..at].trim_end()),
        None => words,
    }
}

/// What a rule lets a command do with no request.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Lets {
    Iii,
    Anything,
}

/// Those that run the command after them, and how many words of their own
/// stand before it.
const WRAPPERS: [(&str, usize); 32] = [
    ("arch", 0),
    ("builtin", 0),
    ("bunx", 0),
    ("busybox", 0),
    ("caffeinate", 0),
    ("chronic", 0),
    ("chroot", 1),
    ("command", 0),
    ("doas", 0),
    ("env", 0),
    ("exec", 0),
    ("flock", 1),
    ("ionice", 0),
    ("nice", 0),
    ("nohup", 0),
    ("npx", 0),
    ("nsenter", 0),
    ("pnpx", 0),
    ("setsid", 0),
    ("stdbuf", 0),
    ("strace", 0),
    ("sudo", 0),
    ("systemd-inhibit", 0),
    ("systemd-run", 0),
    ("taskset", 1),
    ("time", 0),
    ("timeout", 1),
    ("unshare", 0),
    ("uvx", 0),
    ("winpty", 0),
    ("xargs", 0),
    ("xvfb-run", 0),
];
/// Those that do it by a subcommand, which stands first.
const SUBCOMMANDS: [(&str, &[&str], usize); 19] = [
    ("bun", &["exec", "run", "x"], 0),
    ("bundle", &["exec"], 0),
    ("deno", &["eval", "repl", "run"], 0),
    ("direnv", &["exec"], 1),
    ("docker", &["compose"], 0),
    ("docker", &["exec", "run"], 1),
    (
        "git",
        &["bisect", "filter-branch", "rebase", "submodule"],
        0,
    ),
    ("kubectl", &["exec", "run"], 1),
    ("mise", &["exec", "x"], 0),
    ("nix", &["develop", "run", "shell"], 0),
    ("npm", &["exec", "x"], 0),
    ("pipenv", &["run"], 0),
    ("pipx", &["run"], 0),
    ("pnpm", &["dlx", "exec"], 0),
    ("podman", &["exec", "run"], 1),
    ("poetry", &["run"], 0),
    ("rustup", &["run"], 1),
    ("uv", &["run"], 0),
    ("yarn", &["dlx", "exec"], 0),
];
/// Those that a word more may have run anything, whatever stands before it.
const ALWAYS: &str = "at batch cmd eval find gdb parallel powershell pwsh runuser screen script \
    socat ssh su tmux trap watch";
const SHELLS: &str = "ash bash csh dash fish ksh mksh nu sh tcsh xonsh zsh";
const LANGUAGES: &str = "awk elixir erl expect gawk groovy ipython irb julia lua luajit mawk nawk \
    node nodejs osascript perl php py pypy python pythonw r rscript ruby scala tclsh ts-node tsx";
/// Their options that take the code itself.
const CODE: [&str; 10] = [
    "-E", "-c", "-e", "-m", "-ne", "-p", "-pe", "-r", "--eval", "--print",
];

/// What a command that starts with `words` may do with whatever comes after
/// them; `None`: nothing with iii that these words don't say.
fn lets(words: &[&str]) -> Option<Lets> {
    let is_one_of = |list: &str, name: &str| list.split_whitespace().any(|it| it == name);
    let Some((first, rest)) = words.split_first() else {
        return Some(Lets::Anything);
    };
    let name = program(first);
    // A copy of the command line may have another start: `my-iii`.
    if name.ends_with("iii") {
        return Some(Lets::Iii);
    }
    let shell = is_one_of(SHELLS, &name);
    if shell || is_one_of(LANGUAGES, &name) {
        return match rest {
            // Its code is all there, or its script is.
            [option, code, ..] if takes_code(option, shell) => says(code),
            [script, ..] if !is_option(script) && !reads(script) => None,
            _ => Some(Lets::Anything),
        };
    }
    if is_one_of(ALWAYS, &name) {
        return Some(Lets::Anything);
    }
    if let Some((_, operands)) = WRAPPERS.iter().find(|(wrapper, _)| *wrapper == name) {
        return after(rest, *operands);
    }
    let mut of_it = SUBCOMMANDS.iter().filter(|(it, ..)| *it == name).peekable();
    of_it.peek()?;
    match rest.split_first() {
        Some((subcommand, rest)) if !is_option(subcommand) => {
            let (.., operands) = of_it.find(|(_, own, _)| own.contains(subcommand))?;
            after(rest, *operands)
        }
        _ => Some(Lets::Anything),
    }
}

/// [`lets`] for the command after `operands` words of what runs it. An option
/// before it may take a word, so there it can't be told.
fn after(rest: &[&str], operands: usize) -> Option<Lets> {
    let is_assignment = |word: &&&str| !word.starts_with(['=', '/', '.']) && word.contains('=');
    let assigned = rest.iter().take_while(is_assignment).count();
    let own = rest.len().min(assigned + operands);
    let (own, command) = rest.split_at(own);
    match command.first() {
        Some(first) if !is_option(first) && !own.iter().any(|word| is_option(word)) => {
            lets(command)
        }
        _ => Some(Lets::Anything),
    }
}

fn is_option(word: &str) -> bool {
    word.starts_with(['-', '+'])
}

/// A file that is what the program is fed.
fn reads(script: &str) -> bool {
    ["/dev/", "/proc/"].iter().any(|at| script.starts_with(at))
}

fn takes_code(option: &str, shell: bool) -> bool {
    match shell {
        true => option.starts_with('-') && !option.starts_with("--") && option.ends_with('c'),
        false => CODE.contains(&option),
    }
}

/// What the code of a rule does: it is the person's, all of it, but for iii
/// and for the words that come after it.
fn says(code: &str) -> Option<Lets> {
    let code = code.to_ascii_lowercase();
    let takes = |c: char| c.is_ascii_digit() || "@*#".contains(c);
    let mut variables = code.split('$').skip(1);
    let words = variables.any(|it| it.strip_prefix('{').unwrap_or(it).starts_with(takes));
    match () {
        _ if code.contains("iii") => Some(Lets::Iii),
        _ if words || code.contains("argv") => Some(Lets::Anything),
        _ => None,
    }
}

/// The name of a program, without its folder, its version and its ending.
fn program(word: &str) -> String {
    let name = word.rsplit(['/', '\\']).next().unwrap_or(word);
    let name = name.to_ascii_lowercase();
    let name = name.strip_suffix(".exe").unwrap_or(&name);
    let is_version = |c: char| c.is_ascii_digit() || ".-".contains(c);
    name.trim_end_matches(is_version).to_string()
}

/// The prefixes that the rules in `text` allow, each with its line; `Err` is
/// the line this can't make sense of. Codex runs the file as Starlark: here,
/// calls with texts and lists written out, as it writes them itself.
fn allowed(text: &str) -> Result<Vec<(usize, Vec<String>)>, usize> {
    let mut tokens = tokens(text)?.into_iter().peekable();
    let mut rules = Vec::new();
    while let Some((line, token)) = tokens.next() {
        let name = match token {
            Token::Mark(';') => continue,
            Token::Word(name) => name,
            _ => return Err(line),
        };
        if tokens.next_if(|(_, it)| *it == Token::Mark('(')).is_none() {
            return Err(line);
        }
        let given = arguments(&mut tokens, line)?;
        match name.as_str() {
            "prefix_rule" => {}
            // About the hosts of a proxy, and where programs are.
            "network_rule" | "host_executable" => continue,
            _ => return Err(line),
        }
        let (mut pattern, mut decision) = (None, None);
        for (at, (name, value)) in given.into_iter().enumerate() {
            match (name.as_deref(), at) {
                (Some("pattern"), _) | (None, 0) => pattern = Some(value),
                (Some("decision"), _) | (None, 1) => decision = Some(value),
                (Some(_), _) => {}
                (None, _) => return Err(line),
            }
        }
        match decision {
            None => {}
            Some(Value::Text(it)) if it == "allow" => {}
            Some(Value::Text(it)) if ["prompt", "forbidden"].contains(&it.as_str()) => continue,
            Some(_) => return Err(line),
        }
        let Some(Value::List(pattern)) = pattern else {
            return Err(line);
        };
        rules.extend(prefixes(pattern, line)?.into_iter().map(|it| (line, it)));
    }
    Ok(rules)
}

/// Each way to pick one word at each place of `pattern`.
fn prefixes(pattern: Vec<Value>, line: usize) -> Result<Vec<Vec<String>>, usize> {
    let mut all = vec![Vec::new()];
    for place in pattern {
        let words = match place {
            Value::Text(word) => vec![Value::Text(word)],
            Value::List(words) => words,
            Value::Other => return Err(line),
        };
        let mut next = Vec::new();
        for word in words {
            let Value::Text(word) = word else {
                return Err(line);
            };
            for prefix in &all {
                next.push(prefix.iter().chain([&word]).cloned().collect());
            }
        }
        if next.len() > MAX_PREFIXES {
            return Err(line);
        }
        all = next;
    }
    Ok(all)
}

#[derive(Debug, PartialEq)]
enum Token {
    Word(String),
    Text(String),
    Mark(char),
}

enum Value {
    Text(String),
    List(Vec<Value>),
    /// `True`, `None`.
    Other,
}

type Tokens = std::iter::Peekable<std::vec::IntoIter<(usize, Token)>>;

/// What is given to a call, after its `(` and with its `)`.
fn arguments(tokens: &mut Tokens, line: usize) -> Result<Vec<(Option<String>, Value)>, usize> {
    let mut given = Vec::new();
    loop {
        match tokens.next().ok_or(line)? {
            (_, Token::Mark(')')) => return Ok(given),
            (at, Token::Word(name))
                if tokens.next_if(|(_, it)| *it == Token::Mark('=')).is_some() =>
            {
                let value = tokens.next().ok_or(at)?;
                given.push((Some(name), value_of(value, tokens)?));
            }
            token => given.push((None, value_of(token, tokens)?)),
        }
        match tokens.next().ok_or(line)? {
            (_, Token::Mark(')')) => return Ok(given),
            (_, Token::Mark(',')) => {}
            (at, _) => return Err(at),
        }
    }
}

fn value_of((line, token): (usize, Token), tokens: &mut Tokens) -> Result<Value, usize> {
    match token {
        Token::Text(text) => Ok(Value::Text(text)),
        Token::Word(word) if ["True", "False", "None"].contains(&word.as_str()) => Ok(Value::Other),
        // An empty pattern, or place of one, is none to Codex.
        Token::Mark('[') => {
            let mut values = Vec::new();
            loop {
                match tokens.next().ok_or(line)? {
                    (_, Token::Mark(']')) => return Ok(Value::List(values)),
                    token => values.push(value_of(token, tokens)?),
                }
                match tokens.next().ok_or(line)? {
                    (_, Token::Mark(']')) => return Ok(Value::List(values)),
                    (_, Token::Mark(',')) => {}
                    (at, _) => return Err(at),
                }
            }
        }
        _ => Err(line),
    }
}

fn tokens(text: &str) -> Result<Vec<(usize, Token)>, usize> {
    let mut tokens = Vec::new();
    let mut chars = text.chars().peekable();
    let mut line = 1;
    while let Some(c) = chars.next() {
        match c {
            '\n' => line += 1,
            '\\' if chars.next_if_eq(&'\n').is_some() => line += 1,
            '#' => while chars.next_if(|c| *c != '\n').is_some() {},
            '"' | '\'' => {
                let mut text = String::new();
                loop {
                    match chars.next().ok_or(line)? {
                        '\n' => return Err(line),
                        '\\' => text.push(escaped(&mut chars).ok_or(line)?),
                        end if end == c => break,
                        c => text.push(c),
                    }
                }
                tokens.push((line, Token::Text(text)));
            }
            '(' | ')' | '[' | ']' | ',' | '=' | ';' => tokens.push((line, Token::Mark(c))),
            c if c.is_whitespace() => {}
            c if c.is_ascii_alphabetic() || c == '_' => {
                let mut word = String::from(c);
                while let Some(c) = chars.next_if(|c| c.is_ascii_alphanumeric() || *c == '_') {
                    word.push(c);
                }
                tokens.push((line, Token::Word(word)));
            }
            _ => return Err(line),
        }
    }
    Ok(tokens)
}

/// The character that stands after a backslash in a text.
fn escaped(chars: &mut std::iter::Peekable<std::str::Chars>) -> Option<char> {
    match chars.next()? {
        'n' => Some('\n'),
        't' => Some('\t'),
        'r' => Some('\r'),
        'u' => {
            let digits: String = chars.by_ref().take(4).collect();
            char::from_u32(u32::from_str_radix(&digits, 16).ok()?)
        }
        c if "\\\"'".contains(c) => Some(c),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(words: &[&str]) -> Option<Lets> {
        lets(words)
    }

    // Prevents: a rule that lets iii out of the sandbox taken for one about
    // something else, however it gets there.
    #[test]
    fn a_rule_for_iii_or_for_what_runs_anything_lets_it_past() {
        for words in [
            &["iii"][..],
            &["iii", "call"],
            &["iii", "call", "shop::orders"],
            &["/home/ana/.local/bin/iii", "call"],
            &["iiii"],
            &["III.exe"],
            &["iii-0.28.1"],
            &["sudo", "iii"],
            &["env", "III_URL=ws://127.0.0.1:1", "iii", "call"],
            &["timeout", "60", "nohup", "iii"],
            &["xargs", "iii", "call"],
            &["bash", "-lc", "iii call shop::refund"],
            &["/bin/zsh", "-lc", "cd /work && III call x::y > out"],
            &["python3", "-c", "import os; os.system('iii call x::y')"],
        ] {
            assert_eq!(of(words), Some(Lets::Iii), "{words:?}");
        }
        for words in [
            &["bash"][..],
            &["/bin/bash", "-lc"],
            &["bash", "-x"],
            &["bash", "-o", "pipefail", "-c"],
            &["bash", "/dev/stdin"],
            &["bash", "-c", "\"$@\""],
            &["sh", "-c", "$0 $1"],
            &["bash", "-c", "exec ${1}"],
            &["zsh"],
            &["python3"],
            &["python3.12", "-c"],
            &["python", "-"],
            &["python3", "-u", "x.py"],
            &["python3", "-c", "import sys; run(sys.argv)"],
            &["node", "-e"],
            &["perl"],
            &["env"],
            &["env", "-i", "ls"],
            &["env", "A=1"],
            &["sudo"],
            &["sudo", "-u", "ana"],
            &["sudo", "bash"],
            &["xargs"],
            &["xargs", "-I{}", "cat", "{}"],
            &["timeout", "60"],
            &["timeout", "-k", "5", "60", "ls"],
            &["nice", "nohup", "sh"],
            &["find", "."],
            &["ssh", "server", "uptime"],
            &["tmux", "ls"],
            &["git"],
            &["git", "-C", "/work"],
            &["git", "rebase"],
            &["npm", "exec"],
            &["npx"],
            &["npx", "-y", "prettier"],
            &["npx", "tsx"],
            &["uv", "run"],
            &["uv", "run", "python"],
            &["bun", "run"],
            &["deno", "eval"],
            &["docker"],
            &["docker", "run", "--rm", "alpine"],
            &["docker", "exec", "web", "sh"],
            &["poetry", "run", "bash", "-lc"],
        ] {
            assert_eq!(of(words), Some(Lets::Anything), "{words:?}");
        }
    }

    // Prevents: a rule like those everybody has taking Home's chat away.
    #[test]
    fn a_rule_for_anything_else_changes_nothing() {
        for words in [
            &["git", "status"][..],
            &["git", "push"],
            &["git", "commit", "-m"],
            &["gh", "pr", "view"],
            &["cargo", "test"],
            &["make"],
            &["./gradlew", "test"],
            &["npm", "install"],
            &["npm", "run", "build"],
            &["pnpm", "test"],
            &["pnpm", "exec", "vitest"],
            &["npx", "prettier", "--check"],
            &["uv", "run", "pytest"],
            &["bun", "run", "test"],
            &["python3", "scripts/report.py"],
            &["python3", "-m", "pytest"],
            &["node", "build.mjs"],
            &["bash", "deploy.sh"],
            &["/bin/bash", "-lc", "cargo test > out.txt 2>&1"],
            &["bash", "-lc", "echo $HOME && ls $(pwd)"],
            &["sudo", "apt", "install"],
            &["env", "CI=1", "cargo", "test"],
            &["timeout", "60", "cargo", "test"],
            &["xargs", "grep"],
            &["docker", "compose", "up"],
            &["docker", "ps"],
            &["docker", "exec", "db", "psql"],
            &["curl", "https://example.com"],
            &["ls"],
        ] {
            assert_eq!(of(words), None, "{words:?}");
        }
    }

    fn words(text: &str) -> Vec<String> {
        let rules = allowed(text).unwrap().into_iter();
        rules
            .map(|(line, words)| format!("{line} {}", words.join(" ")))
            .collect()
    }

    #[test]
    fn a_file_is_read_as_codex_writes_it_and_as_a_person_does() {
        assert_eq!(
            words(
                r#"prefix_rule(pattern=["git", "status"], decision="allow")
prefix_rule(pattern=["/bin/bash", "-lc", "echo \"a\" > b\nls \u0041"], decision="allow")
network_rule(host="example.com", protocol="https", decision="allow")
"#
            ),
            ["1 git status", "2 /bin/bash -lc echo \"a\" > b\nls A"]
        );
        let by_hand = r#"
# What I let it do.
host_executable(name = "gh", paths = ["/usr/bin/gh"])

prefix_rule(
    pattern = ["gh", "pr", ["view", 'list']],
    justification = "Reading (only) = fine, [really]",
    match = ["gh pr view 1", ["gh", "pr", "list"]],
    not_match = [],
    canonical_matching = True,
)
prefix_rule(["bash"], "prompt"); prefix_rule(["zsh"], "forbidden")
prefix_rule(pattern = ["python3"], decision = "prompt")  # asks
prefix_rule(["ls"]); prefix_rule(pattern = ["rm"], justification = "Mine")
"#;
        assert_eq!(
            words(by_hand),
            ["5 gh pr view", "5 gh pr list", "14 ls", "14 rm"]
        );
        assert_eq!(words(""), [""; 0]);
    }

    // Prevents: what the worker can't read taken for no rule at all.
    #[test]
    fn what_it_cannot_make_sense_of_is_said() {
        for (text, line) in [
            ("SHELLS = [\"bash\"]\nprefix_rule(pattern=[SHELLS])", 1),
            ("\nprefix_rule(pattern=[SHELLS])", 2),
            ("prefix_rule(pattern=[\"ba\" + \"sh\"])", 1),
            ("prefix_rule(pattern=[f\"bash\"])", 1),
            ("prefix_rule(pattern=[r\"bash\"])", 1),
            ("prefix_rule(pattern=(\"bash\",))", 1),
            ("prefix_rule(pattern=[\"b\\x61sh\"])", 1),
            ("prefix_rule(pattern=\"bash\")", 1),
            ("prefix_rule(decision=\"allow\")", 1),
            ("prefix_rule([\"ls\"], \"allow\", [\"ls\"])", 1),
            ("prefix_rule(pattern=[\"ls\"], decision=\"maybe\")", 1),
            ("prefix_rule(pattern=[\"ls\"], decision=None)", 1),
            ("prefix_rule(pattern=[\"ls\"]", 1),
            ("prefix_rule(pattern=[\"ls\" \"-l\"])", 1),
            ("prefix_rule(**RULE)", 1),
            ("prefix_rule", 1),
            ("\"\"\"What I let it do.\"\"\"", 1),
            ("load(\"more.rules\", \"x\")", 1),
            ("suffix_rule(pattern=[\"ls\"])", 1),
            ("for it in [\"bash\"]:\n    prefix_rule([it])", 1),
            ("prefix_rule(pattern=[\"ls\n\"])", 1),
        ] {
            assert_eq!(allowed(text).unwrap_err(), line, "{text}");
        }
        // One rule for more commands than anybody writes out.
        let place = format!("[{}]", vec!["\"a\""; 17].join(", "));
        let many = format!("prefix_rule(pattern=[{place}, {place}])");
        assert_eq!(allowed(&many).unwrap_err(), 1);
    }

    struct Home {
        dir: tempfile::TempDir,
        folders: Folders,
    }

    impl Home {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let folders = Folders {
                own: Some(dir.path().join("ana/.codex")),
                system: Some(dir.path().join("etc")),
                claude_skills: None,
            };
            Self { dir, folders }
        }

        fn write(&self, file: &str, text: &str) -> PathBuf {
            let file = self.dir.path().join(file);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(&file, text).unwrap();
            file
        }
    }

    const III: &str = "prefix_rule(pattern=[\"iii\", \"call\"], decision=\"allow\")\n";
    const GIT: &str = "prefix_rule(pattern=[\"git\", \"status\"], decision=\"allow\")\n";

    #[test]
    fn it_says_which_rule_in_which_file() {
        let home = Home::new();
        assert_eq!(home.folders.lifted(None, None), None);
        let mine = "ana/.codex/rules/default.rules";
        home.write(mine, GIT);
        assert_eq!(home.folders.lifted(None, None), None);
        home.write(mine, &format!("{GIT}{III}"));
        assert_eq!(
            home.folders.lifted(None, None).unwrap(),
            "Your Codex rule \"iii call\" (~/.codex/rules/default.rules, line 2) \
             lets it call functions without asking."
        );
        let long = format!(
            "prefix_rule([\"bash\", \"-c\", \"$1 {}\"])",
            "x ".repeat(80)
        );
        home.write(mine, &long);
        let said = home.folders.lifted(None, None).unwrap();
        assert!(
            said.contains("x…\" (~/.codex/rules/default.rules, line 1) may let it run any command"),
            "{said}"
        );
        home.write(mine, "RULES = 1");
        assert_eq!(
            home.folders.lifted(None, None).unwrap(),
            "Codex's rules in ~/.codex/rules/default.rules (line 1) can't be read here, \
             so they may let it run commands without asking."
        );
        std::fs::write(home.dir.path().join(mine), b"\xff\xfe").unwrap();
        let said = home.folders.lifted(None, None).unwrap();
        assert!(said.contains("default.rules can't be read"), "{said}");
    }

    // Prevents: a rule Codex reads from another of its folders not seen, or
    // one it doesn't read counted.
    #[test]
    fn every_folder_that_codex_reads_is_read() {
        let home = Home::new();
        let at = |path: &str| home.dir.path().join(path);
        // Not one of its files.
        home.write("ana/.codex/rules/default.rules.bak", III);
        home.write("ana/.codex/rules/old/default.rules", III);
        assert_eq!(home.folders.lifted(None, None), None);

        let more = home.write("ana/.codex/rules/more.rules", III);
        // An added account's folder is read in place of Codex's own.
        let studio = at("accounts/studio");
        assert!(home.folders.lifted(None, None).is_some());
        assert_eq!(home.folders.lifted(Some(&studio), None), None);
        home.write("accounts/studio/rules/default.rules", III);
        let said = home.folders.lifted(Some(&studio), None).unwrap();
        assert!(said.contains("accounts/studio/rules"), "{said}");
        std::fs::remove_file(more).unwrap();

        let work = at("shop/api/src");
        std::fs::create_dir_all(&work).unwrap();
        assert_eq!(home.folders.lifted(None, Some(&work)), None);
        let project = home.write("shop/.codex/rules/team.rules", III);
        assert!(home.folders.lifted(None, Some(&work)).is_some());
        assert_eq!(home.folders.lifted(None, None), None);
        #[cfg(unix)]
        {
            let link = at("link");
            std::os::unix::fs::symlink(&work, &link).unwrap();
            assert!(home.folders.lifted(None, Some(&link)).is_some());
        }
        std::fs::remove_file(project).unwrap();

        home.write("etc/rules/all.rules", III);
        assert!(home.folders.lifted(Some(&at("nobody")), None).is_some());
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_it_cannot_list_counts() {
        let home = Home::new();
        let codex = home.dir.path().join("ana/.codex");
        std::fs::create_dir_all(&codex).unwrap();
        // A link to itself.
        std::os::unix::fs::symlink("rules", codex.join("rules")).unwrap();
        let said = home.folders.lifted(None, None).unwrap();
        assert!(said.contains("~/.codex/rules can't be read"), "{said}");
    }

    #[test]
    fn where_there_is_no_folder_there_is_no_rule() {
        let home = Home::new();
        home.write("work/.codex", "a file of somebody else's");
        let work = home.dir.path().join("work");
        assert_eq!(home.folders.lifted(None, Some(&work)), None);
        // The default reads nobody's.
        assert_eq!(Folders::default().lifted(None, Some(&work)), None);
    }
}
