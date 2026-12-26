//! What a shell command of another harness's agent does with the `iii`
//! command line. One call on a line of its own is that function, and the
//! conversation's policy judges it. A call written any other way is not read
//! further: the agent is told how to write it, so nothing here has to follow
//! what a shell makes of a line.
//!
//! It reads text. A command that hides the name from its reader (`$x call`,
//! a script in a file, a program with an SDK) is not seen here: it is the
//! agent's own permission rules that it meets.

/// The subcommand that calls a function, and its aliases.
const CALLS: [&str; 3] = ["call", "trigger", "t"];
const SUBCOMMANDS: [&str; 13] = [
    "observe", "build", "cloud", "project", "compose", "registry", "ps", "kill", "update", "help",
    "worker", "console", "start",
];
/// Words a command can stand behind and still be what runs.
const BEFORE_A_COMMAND: [&str; 26] = [
    "!", "builtin", "command", "coproc", "do", "doas", "elif", "else", "env", "eval", "exec", "if",
    "nice", "nohup", "setsid", "stdbuf", "sudo", "then", "time", "timeout", "until", "watch",
    "while", "xargs", "--", "chronic",
];
/// What points the command line at another engine.
const ENGINE_VARIABLES: [&str; 3] = ["III_URL", "III_ENGINE", "III_CALL_DEFAULTS"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reading {
    /// It does nothing with iii that can be read.
    Elsewhere,
    /// `iii call`, one function and what it is given.
    Call(Call),
    /// It asks the command line how it is used.
    Help,
    /// iii in another way: another subcommand, another engine.
    Other,
    /// A call that is not alone on its line, or not plainly written.
    Tangled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    pub function_id: String,
    /// `None`: the engine's `default` one.
    pub namespace: Option<String>,
    /// What it is given, as written once the shell has taken the quotes off.
    pub given: Vec<String>,
}

pub fn read(command: &str) -> Reading {
    match alone(command.trim_matches([' ', '\t', '\n'])) {
        Some(words) if words[0] == "iii" => alone_with_iii(&words[1..]),
        _ => within(command),
    }
}

/// The function ids a command names, in the order they stand.
pub fn named(command: &str) -> Vec<String> {
    let words = commands(command).into_iter().flatten();
    words
        .flat_map(|word| {
            // One colon only parts two ids: `"id":"a::b"`, its quotes gone.
            let joined = word.replace("::", "\0");
            let ids = joined.split(|c: char| c != '\0' && (c == ':' || !is_id(c)));
            ids.map(|id| id.replace('\0', "::")).collect::<Vec<_>>()
        })
        .filter(|id| id.contains("::"))
        .collect()
}

fn alone_with_iii(args: &[String]) -> Reading {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        ["-h" | "--help" | "-V" | "--version"] | ["help", ..] => Reading::Help,
        [subcommand, rest @ ..] if CALLS.contains(subcommand) => call(rest),
        _ => Reading::Other,
    }
}

fn call(args: &[&str]) -> Reading {
    let (mut function_id, mut namespace, mut given) = (None, None, Vec::new());
    let mut args = args.iter().copied();
    while let Some(arg) = args.next() {
        let (option, value) = match arg.split_once('=') {
            Some((option, value)) if option.starts_with("--") => (option, Some(value)),
            _ => (arg, None),
        };
        match (option, value) {
            ("-h" | "--help", None) => return Reading::Help,
            ("--no-follow" | "--print-result", None) => {}
            ("--json" | "--timeout-ms" | "-n" | "--namespace", value) => {
                // Clap takes no value that looks like an option after a space.
                let next = || args.next().filter(|next| !next.starts_with('-'));
                let Some(value) = value.or_else(next) else {
                    return Reading::Other;
                };
                match option {
                    "--json" => given.push(value.to_string()),
                    "--timeout-ms" => {}
                    // Said twice, which one counts is the command line's.
                    _ if namespace.is_some() || !plain(value) => return Reading::Other,
                    _ => namespace = Some(value.to_string()),
                }
            }
            _ if option.starts_with('-') => return Reading::Other,
            _ if function_id.is_none() && plain(arg) => function_id = Some(arg.to_string()),
            _ if function_id.is_some() && arg.contains('=') => given.push(arg.to_string()),
            _ => return Reading::Other,
        }
    }
    match function_id {
        Some(function_id) => Reading::Call(Call {
            function_id,
            namespace,
            given,
        }),
        None => Reading::Other,
    }
}

fn is_id(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, ':' | '_' | '-' | '.')
}

fn plain(id: &str) -> bool {
    !id.is_empty() && id.chars().all(is_id)
}

/// The words of a command that is one command and says what it says: every
/// character that a shell reads as something else is quoted. `None`: it isn't.
fn alone(command: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut chars = command.chars();
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' => words.extend(word.take()),
            '\'' => {
                let word = word.get_or_insert_default();
                loop {
                    match chars.next()? {
                        '\'' => break,
                        c => word.push(printed(c)?),
                    }
                }
            }
            '"' => {
                let word = word.get_or_insert_default();
                loop {
                    match chars.next()? {
                        '"' => break,
                        '$' | '`' => return None,
                        '\\' => match chars.next()? {
                            c @ ('"' | '\\' | '$' | '`') => word.push(c),
                            '\n' => return None,
                            c => word.extend(['\\', printed(c)?]),
                        },
                        c => word.push(printed(c)?),
                    }
                }
            }
            // zsh reads `=name` as a path to it.
            '=' if word.is_none() => return None,
            c if c.is_alphanumeric() || "_-./:=,+@%".contains(c) => {
                word.get_or_insert_default().push(c);
            }
            _ => return None,
        }
    }
    words.extend(word);
    (!words.is_empty()).then_some(words)
}

fn printed(c: char) -> Option<char> {
    (!c.is_control() || matches!(c, '\n' | '\t')).then_some(c)
}

/// What a command that is not plainly one call does with iii, wherever in it.
fn within(command: &str) -> Reading {
    let commands = commands(command);
    // The first word after `iii` that is no option of it.
    let subcommand = |after: &[String]| {
        let word = after.iter().find(|word| !word.starts_with('-'));
        word.cloned().unwrap_or_default()
    };
    let calls = |words: &Vec<String>| {
        // Under any name: a copy of the command line, a link to it.
        let mut pairs = words.windows(2);
        pairs.any(|pair| CALLS.contains(&&*pair[0]) && pair[1].contains("::"))
            || words
                .iter()
                .enumerate()
                .any(|(at, word)| is_iii(word) && CALLS.contains(&&*subcommand(&words[at + 1..])))
    };
    if ENGINE_VARIABLES.iter().any(|name| command.contains(name)) {
        return Reading::Other;
    }
    if commands.iter().any(calls) {
        return Reading::Tangled;
    }
    let uses = |words: &Vec<String>| {
        words.iter().enumerate().any(|(at, word)| {
            let next = subcommand(&words[at + 1..]);
            is_iii(word)
                && (SUBCOMMANDS.contains(&&*next)
                    || next.starts_with('$')
                    || words[..at].iter().all(|before| {
                        let before = before.as_str();
                        BEFORE_A_COMMAND.contains(&before)
                            || before.starts_with('-')
                            || before.starts_with(|c: char| c.is_ascii_digit())
                            || before.contains('=')
                    }))
        })
    };
    if commands.iter().any(uses) {
        return Reading::Other;
    }
    Reading::Elsewhere
}

/// `iii`, or a path to it. A file system may read it in any case.
fn is_iii(word: &str) -> bool {
    let name = word.rsplit('/').next().unwrap_or(word);
    name.eq_ignore_ascii_case("iii")
}

/// The commands of a line and their words, as if nothing in it were quoted:
/// what is only text to this shell may be a command to the next one.
fn commands(text: &str) -> Vec<Vec<String>> {
    let mut commands = vec![vec![String::new()]];
    for c in text.chars() {
        match c {
            '\'' | '"' | '\\' => {}
            '\n' | '\r' | ';' | '|' | '&' | '(' | ')' | '<' | '>' | '`' => {
                commands.push(vec![String::new()]);
            }
            c if c.is_whitespace() || matches!(c, '{' | '}' | ',') => {
                commands.last_mut().unwrap().push(String::new());
            }
            c => commands.last_mut().unwrap().last_mut().unwrap().push(c),
        }
    }
    for words in &mut commands {
        words.retain(|word| !word.is_empty());
    }
    commands
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call_of(command: &str) -> Call {
        match read(command) {
            Reading::Call(call) => call,
            other => panic!("{command}: {other:?}"),
        }
    }

    #[test]
    fn one_call_on_its_line_is_that_function() {
        for command in [
            "iii call home::look",
            "  iii\tcall   home::look \n",
            "'iii' \"call\" home::look",
            "iii call 'home::look'",
            "iii call ho\"me::\"look",
            "i'i'i c\"a\"ll home::look",
            "iii trigger home::look",
            "iii call home::look --json '{\"a\": \"b | c; $(d) `e` && iii call x::y\"}'",
            "iii call --json '{}' --timeout-ms 5000 home::look",
            "iii call home::look --json='{}' --no-follow --print-result",
            "iii call home::look title='Olá\nmundo' when=já n=1,2",
            "iii call home::look --json \"{\\\"a\\\": \\\"it's\\\"}\"",
        ] {
            let call = call_of(command);
            assert_eq!(call.function_id, "home::look", "{command}");
            assert_eq!(call.namespace, None, "{command}");
        }
        for command in [
            "iii call -n laptop home::look a=b",
            "iii call home::look a=b --namespace laptop",
            "iii call home::look a=b --namespace=laptop",
        ] {
            let call = call_of(command);
            assert_eq!(call.namespace.as_deref(), Some("laptop"), "{command}");
            assert_eq!(call.given, ["a=b"], "{command}");
        }
        assert_eq!(
            call_of(r#"iii call state::set --json '{"scope": "x"}' key=y"#).given,
            [r#"{"scope": "x"}"#, "key=y"]
        );
    }

    // Prevents: a line that runs more than the one function the harness reads
    // out of it.
    #[test]
    fn a_call_written_in_any_other_way_is_not_read_as_one() {
        for command in [
            "iii call home::look | sh",
            "iii call home::look && rm -rf x",
            "iii call home::look; ls",
            "iii call home::look & ls",
            "iii call home::look\nls",
            "iii call home::look > /tmp/x",
            "iii call home::look a=$(cat x)",
            "iii call home::look a=`cat x`",
            "iii call home::look a=$X",
            "iii call home::look --json \"$(cat x)\"",
            "iii call home::look --json \"{\\\"a\\\": \\\"$X\\\"}\"",
            "iii call home::look --json \"`cat x`\"",
            "iii call home::look --json {\"a\":1}",
            "iii call home::look a=*",
            "iii call home::look a=~",
            "iii call home::look # a",
            "iii call home::look a=$'x'",
            "iii call home::look \\\n a=b",
            "iii call $X home::look",
            "iii call \"home::look",
            "cd /tmp && iii call home::look",
            "FOO=1 iii call home::look",
            "env iii call home::look",
            "env -u HOME iii call home::look",
            "command iii call home::look",
            "/usr/local/bin/iii call home::look",
            "~/.local/bin/iii call home::look",
            "\\iii call home::look",
            "i\\ii call home::look",
            "III call home::look",
            "iiii call home::look",
            "echo home::look | xargs iii call",
            "sh -c 'iii call home::look'",
            "bash -c \"iii call home::look\"",
            "sh -c \"sh -c 'iii call home::look'\"",
            "bash <<'EOF'\niii call home::look\nEOF",
            "bash <<< 'iii call home::look'",
            "eval iii call home::look",
            "{iii,call,home::look}",
            "$(which iii) call home::look",
            "`which iii` call home::look",
            "$III call home::look",
            "$'\\x69ii' call home::look",
            "a=ii; i$a call home::look",
            "for f in home::look; do iii call $f; done",
            "python3 -c \"import os; os.system('iii call home::look')\"",
            "ssh box iii call home::look",
            "watch iii t home::look",
            "iii\u{a0}call home::look",
            "iii call home::look \u{1b}[2K",
            "iii call home：：look",
        ] {
            assert_eq!(read(command), Reading::Tangled, "{command}");
        }
    }

    #[test]
    fn iii_in_another_way_is_for_the_person() {
        for command in [
            "iii",
            "iii call",
            "iii compose down",
            "iii compose restart 'home' | cat",
            "iii observe state::on-changed",
            "sudo iii kill",
            "iii ps && ls",
            "xargs iii < list",
            "iii $X home::look",
            "echo x::y | xargs -n 1 iii $X",
            "iii c?ll home::look",
            "timeout 5 iii",
            "III_URL=ws://127.0.0.1:1 iii call home::look",
            "export III_URL=ws://127.0.0.1:1",
            "export III_ENGINE_WS_URL=ws://127.0.0.1:1",
            "III_CALL_DEFAULTS='{}' iii call home::look",
            "iii --engine ws://127.0.0.1:1 call home::look",
            "iii call home::look --engine ws://127.0.0.1:1",
            "iii call home::look --engine=ws://127.0.0.1:1",
            "iii call home::look --address 127.0.0.1",
            "iii call home::look --port 1",
            "iii call home::look --new-option",
            "iii call home::look -nlaptop",
            "iii call home::look -n laptop -n default",
            "iii call home::look -n",
            "iii call home::look --json --engine",
            "iii call home::look another::one",
            "iii call laptop/home::look",
            "iii call -- home::look",
        ] {
            assert_eq!(read(command), Reading::Other, "{command}");
        }
        for command in [
            "iii --help",
            "iii help call",
            "iii call --help",
            "iii call home::look -h",
        ] {
            assert_eq!(read(command), Reading::Help, "{command}");
        }
    }

    #[test]
    fn a_folder_or_a_word_is_not_the_command_line() {
        for command in [
            "",
            "ls",
            "ls iii",
            "ls ~/work/iii",
            "cd /home/ana/iii && git status",
            "cat iii/README.md",
            "git log --oneline | grep iii",
            "grep -rn 'x::y' src",
            "rg call src/iii",
            "cargo test call",
            // Another command, whatever it looks like.
            "\u{456}ii call",
        ] {
            assert_eq!(read(command), Reading::Elsewhere, "{command}");
        }
    }

    #[test]
    fn every_function_a_line_names_is_found() {
        assert_eq!(
            named("III_URL=ws://x:1 iii call 'approval::re'solve --json '{\"a\":\"b::c\"}'"),
            ["approval::resolve", "b::c"]
        );
        assert!(named("ls ws://x:1 a:b").is_empty());
    }
}
