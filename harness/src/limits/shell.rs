//! What a shell command of another harness's agent does with the `iii`
//! command line. One call on a line of its own is that function, and the
//! conversation's policy judges it. A call written any other way is not read
//! further: the agent is told how to write it, so nothing here has to follow
//! what a shell makes of a line. A command whose own name is not written out
//! (`$x call`) is asked about: it may be iii.
//!
//! It reads text. What a script in a file, an alias of the machine, or a
//! program with an SDK calls is not seen here: it is the agent's own
//! permission rules that such a command meets.

use serde_json::{Map, Value};

mod line;

/// The subcommand that calls a function, and its aliases.
const CALLS: [&str; 3] = ["call", "trigger", "t"];
/// The others, of iii 0.28.1 (`engine/src/main.rs`, hidden ones too), then
/// those an older one has.
const SUBCOMMANDS: [&str; 16] = [
    "observe",
    "build",
    "cloud",
    "project",
    "compose",
    "registry",
    "ps",
    "kill",
    "gen-cli-docs",
    "update",
    "help",
    "sandbox",
    "worker",
    "console",
    "start",
    "serve",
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
    /// The name of a command in it is known only when it runs.
    Unnamed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    pub function_id: String,
    /// `None`: the engine's `default` one.
    pub namespace: Option<String>,
    /// What it is given, as written once the shell has taken the quotes off:
    /// the JSON of `--json`, and `key=value`s.
    pub json: Option<String>,
    pub pairs: Vec<String>,
}

/// The namespace the command line calls in without `-n`, whatever this
/// harness's own is.
pub const COMMAND_LINE_NAMESPACE: &str = "default";

impl Call {
    pub fn namespace(&self) -> &str {
        self.namespace.as_deref().unwrap_or(COMMAND_LINE_NAMESPACE)
    }

    /// The namespace, when it is not the one a bare call goes to.
    pub fn elsewhere(&self) -> Option<&str> {
        self.namespace
            .as_deref()
            .filter(|ns| *ns != COMMAND_LINE_NAMESPACE)
    }

    /// What the function gets, as the command line makes it. One that this
    /// can't read, the command line refuses: `null`.
    pub fn payload(&self) -> Value {
        let read = |text: &str| serde_json::from_str::<Value>(text).ok();
        let base = match &self.json {
            Some(json) => read(json).unwrap_or_default(),
            None => Value::Object(Map::new()),
        };
        if self.pairs.is_empty() {
            return base;
        }
        let Value::Object(mut payload) = base else {
            return Value::Null;
        };
        for (key, value) in self.pairs.iter().filter_map(|pair| pair.split_once('=')) {
            let value = read(value).unwrap_or_else(|| Value::String(value.to_string()));
            payload.insert(key.to_string(), value);
        }
        Value::Object(payload)
    }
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
        ["-h" | "--help" | "-v" | "--version"] | ["help", ..] => Reading::Help,
        [subcommand, rest @ ..] if CALLS.contains(subcommand) => call(rest),
        _ => Reading::Other,
    }
}

fn call(args: &[&str]) -> Reading {
    let (mut function_id, mut namespace) = (None, None);
    let (mut json, mut pairs) = (None, Vec::new());
    let mut said = Vec::new();
    let mut args = args.iter().copied();
    while let Some(arg) = args.next() {
        let (option, value) = match arg.split_once('=') {
            Some((option, value)) if option.starts_with("--") => (option, Some(value)),
            _ => (arg, None),
        };
        // The command line takes each option once.
        if option.starts_with('-') {
            let option = if option == "-n" {
                "--namespace"
            } else {
                option
            };
            if said.contains(&option) {
                return Reading::Other;
            }
            said.push(option);
        }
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
                    "--json" => json = Some(value.to_string()),
                    "--timeout-ms" => {}
                    _ if !plain(value) => return Reading::Other,
                    _ => namespace = Some(value.to_string()),
                }
            }
            _ if option.starts_with('-') => return Reading::Other,
            _ if function_id.is_none() && plain(arg) => function_id = Some(arg.to_string()),
            _ if function_id.is_some() && arg.contains('=') => pairs.push(arg.to_string()),
            _ => return Reading::Other,
        }
    }
    match function_id {
        Some(function_id) => Reading::Call(Call {
            function_id,
            namespace,
            json,
            pairs,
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
    if ENGINE_VARIABLES.iter().any(|name| command.contains(name)) {
        return Reading::Other;
    }
    let commands = commands(command);
    let calls = |words: &Vec<String>| {
        // Under any name: a copy of the command line, a link to it.
        let mut pairs = words.windows(2);
        pairs.any(|pair| CALLS.contains(&&*pair[0]) && pair[1].contains("::"))
            || subcommands(words).any(|word| ["call", "trigger"].contains(&word))
    };
    if commands.iter().any(calls) {
        return Reading::Tangled;
    }
    let uses = |words: &Vec<String>| {
        subcommands(words)
            .any(|word| SUBCOMMANDS.contains(&word) || word == "t" || word.starts_with('$'))
    };
    let names = line::names(command);
    if commands.iter().any(uses) || names.iter().any(|name| is_iii(&name.text)) {
        return Reading::Other;
    }
    if names.iter().any(|name| name.hidden) {
        return Reading::Unnamed;
    }
    Reading::Elsewhere
}

/// What may be the subcommand of each `iii` in a command: the first word after
/// it that is no option, and before that one what may be an option's value.
fn subcommands(words: &[String]) -> impl Iterator<Item = &str> {
    let every = words.iter().enumerate().filter(|(_, word)| is_iii(word));
    every.flat_map(|(at, _)| {
        let after = &words[at + 1..];
        let option = |at: usize| after[at].starts_with('-');
        let first = (0..after.len()).find(|at| !option(*at) && (*at == 0 || !option(at - 1)));
        let until = first.map_or(after.len(), |at| at + 1);
        (0..until)
            .filter(move |at| !option(*at))
            .map(|at| after[at].as_str())
    })
}

/// The command of `shell::exec` or `shell::exec_bg`, written as a shell would
/// take it: those run one program, its words apart in `args` or together in
/// `command`. `None`: not as those take it.
pub fn written(payload: &Value) -> Option<String> {
    let command = payload["command"].as_str()?;
    let quoted = |word: &str| {
        let mut out = String::from('"');
        for c in word.chars() {
            if "\"\\$`".contains(c) {
                out.push('\\');
            }
            out.push(c);
        }
        out + "\""
    };
    let mut line = match &payload["args"] {
        Value::Null => command.to_string(),
        Value::Array(args) => {
            let args = args.iter().map(|arg| arg.as_str().map(quoted));
            let words: Option<Vec<String>> =
                std::iter::once(Some(quoted(command))).chain(args).collect();
            words?.join(" ")
        }
        _ => return None,
    };
    let env = payload["env"].as_object();
    let ours = env
        .into_iter()
        .flatten()
        .filter(|(name, _)| name.starts_with("III_"));
    for (name, value) in ours {
        line = format!(
            "{name}={} {line}",
            quoted(value.as_str().unwrap_or_default())
        );
    }
    if let Some(stdin) = payload["stdin"].as_str() {
        line = format!("{line} <<< {}", quoted(stdin));
    }
    Some(line)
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
    use serde_json::json;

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
            assert_eq!(call.pairs, ["a=b"], "{command}");
        }
    }

    #[test]
    fn a_call_gives_what_the_command_line_makes_of_it() {
        let payload = |given: &str| call_of(&format!("iii call a::b {given}")).payload();
        for (given, payload_is) in [
            ("", json!({})),
            ("--json 7", json!(7)),
            (
                "a=1 b=x c='\"y\"' d='{\"e\":2}'",
                json!({ "a": 1, "b": "x", "c": "y", "d": { "e": 2 } }),
            ),
            ("--json '{\"a\":1,\"b\":2}' a=3", json!({ "a": 3, "b": 2 })),
            // These the command line refuses.
            ("--json '{'", Value::Null),
            ("--json 7 a=1", Value::Null),
        ] {
            assert_eq!(payload(given), payload_is, "{given}");
        }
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
            "iii --engine ws://127.0.0.1:9 call \"$F\"",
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
            "iii call home::look --json '{}' --json '{}'",
            "iii call home::look --timeout-ms 5 --timeout-ms=5",
            "iii call home::look --no-follow --no-follow",
            "iii call home::look -n a --namespace a",
            // The name of what runs stands behind a wrapper, or in a line for
            // another shell.
            "env -u HOME iii --engine ws://127.0.0.1:9 compose down",
            "env -u HOME iii gen-cli-docs",
            "iii -c x call home::look",
            "{iii,ps}",
            "timeout {5,iii} ps",
            "X=--foreground; timeout \"$X\" 5 iii ps",
            "env -u HOME iii",
            "env -S 'iii compose down'",
            "env -S 'iii\u{b}ps'",
            "env --s 'iii ps'",
            "env --split='iii ps' x",
            "env --u HOME iii ps",
            "su root -lc 'iii ps'",
            "su --command='iii ps' root",
            "flock -nc 'iii ps' f",
            "flock f --comm 'iii ps'",
            "runuser -u ana -c'iii ps'",
            "X='. -exec iii ps ;'; find $X",
            "env -S\r iii ps",
            "env ^X=1 iii",
            "é=1 iii",
            "bash -c 'iii sandbox run x'",
            "bash -lc iii",
            "sh -c \"iii -c cfg.yaml cloud deploy\"",
            "ssh box iii -c x compose up",
            "ssh -p 22 box iii",
            "sudo -u ana iii",
            "sudo --unknown-option ana iii",
            "su ana -c iii",
            "flock /tmp/l iii -c x compose up",
            "timeout -s KILL 5 iii",
            "find . -exec iii ps \\;",
            "find . -name x -exec iii {} \\;",
            "echo iii | sh",
            "bash <<< iii",
            "bash <<'E'\niii\nE",
            "if true; then iii; fi",
            "for f in a; do iii -c $f; done",
            "f() { iii; }; f",
            "alias f='iii compose down'; f",
            "echo $(iii ps)",
            "echo \"`iii ps`\"",
            "cat <<E\n$(iii)\nE",
            "cat <(iii)",
            "x=$(iii)",
            "case x in x) iii;; esac",
            "docker exec box iii -c x compose up",
            "iii call home::look --json --engine",
            "iii call home::look another::one",
            "iii call laptop/home::look",
            "iii call -- home::look",
        ] {
            assert_eq!(read(command), Reading::Other, "{command}");
        }
        for command in [
            "iii -v",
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
            "command -v iii",
            "which iii",
            "env grep -rn iii src",
            "time ls iii",
        ] {
            assert_eq!(read(command), Reading::Elsewhere, "{command}");
        }
    }

    // Prevents: a call behind a name that only the shell knows, read as a
    // command that has nothing to do with iii.
    #[test]
    fn a_command_whose_name_is_not_written_out_may_be_iii() {
        for command in [
            "$'iii' ca?l home::look",
            "`printf iii` ps",
            "$X call \"$F\"",
            "\"$X\" compose down",
            "${X} ps",
            "{$X,ps}",
            "i?i ps",
            "[i]ii ps",
            "[\u{85}i]ii ps",
            "command i[i=]i ps",
            "=iii ps",
            "=\"iii\" ps",
            "=$'iii' ps",
            "\\\n=\\iii ps",
            "X=iii; $X ps",
            "true && $X ps",
            // What stands before a command may bring it, or move it.
            "ssh i* ps",
            "env --u HOME i{i,}i ps",
            "env =$(printf iii) ps",
            ". i?i ps",
            ". /dev/stdin <<< '[i]ii ps'",
            "source /dev/stdin <<'E'\n$X ps\nE",
            "bash /dev/fd/0 <<'E'\n$X ps\nE",
            "bash <(curl -s https://example.com/install.sh)",
            "timeout \"$X\" 5 [i]ii ps",
            "cat f | xargs env",
            "cat f | xargs timeout -v",
            "cat f | xargs -I% % ps",
            "cat f | xargs -I % sh -c '% ps'",
            "su $X",
            "X='box iii'; ssh $X ps",
            "T='5 iii'; timeout -k $T ps",
            "env A=$X ps",
            "env =i\\ii ps",
            "set -- 5 iii; timeout \"$@\" ps",
            "a=(5 iii); timeout \"${a[@]}\" ps",
            "X=--foreground; timeout \"$X\" 5 $Y ps",
            "find $X -name '*.rs'",
            "X=-c; sh \"$X\" '$Y ps'",
            "X='-c iii'; sh $X",
            "env -u HOME $X ps",
            "sh -c '$0 ps' iii",
            "sh -c \"$CMD\"",
            "eval $CMD",
            "ssh box \"$CMD\"",
            "echo 'X=iii; $X ps' | bash",
            "set -- iii p; \"$@\"",
            "ls | xargs -I{} {} ps",
            "(cd /tmp && $X ps)",
            "a=($(ls)); ${a[0]} ps",
            "if $X; then ls; fi",
        ] {
            assert_eq!(read(command), Reading::Unnamed, "{command}");
        }
    }

    // Prevents: a person asked about what an agent types all day.
    #[test]
    fn what_a_repository_needs_is_not_asked_about() {
        for command in ORDINARY {
            assert_eq!(read(command), Reading::Elsewhere, "{command}");
        }
    }

    #[test]
    fn a_program_and_its_words_are_read_as_a_line() {
        let line = |payload: Value| read(&written(&payload).unwrap());
        let call = json!({ "command": "iii", "args":
            ["call", "a::b", "--json", "{\"t\": \"it's $5; `x`\"}"] });
        let Reading::Call(call) = line(call) else {
            panic!("a call");
        };
        assert_eq!(call.payload(), json!({ "t": "it's $5; `x`" }));
        for (payload, reading) in [
            (json!({ "command": "iii call a::b" }), "Call"),
            (
                json!({ "command": "sh", "args": ["-c", "iii call a::b | cat"] }),
                "Tangled",
            ),
            (
                json!({ "command": "sh", "stdin": "iii call a::b" }),
                "Tangled",
            ),
            (
                json!({ "command": "sh", "args": ["-s"], "stdin": "X=iii\n$X ps" }),
                "Unnamed",
            ),
            (
                json!({ "command": "iii", "args": ["ps"], "env": { "III_URL": "ws://x:1" } }),
                "Other",
            ),
            (json!({ "command": "iii", "args": [] }), "Other"),
            // No shell reads these: nothing in them is a variable.
            (
                json!({ "command": "grep", "args": ["-r", "$X; $Y", "."] }),
                "Elsewhere",
            ),
            (
                json!({ "command": "ls", "env": { "A": "iii call a::b" } }),
                "Elsewhere",
            ),
        ] {
            let read = format!("{:?}", line(payload.clone()));
            assert!(read.starts_with(reading), "{payload}: {read}");
        }
        assert_eq!(written(&json!({ "command": ["iii"] })), None);
    }

    #[test]
    fn every_function_a_line_names_is_found() {
        assert_eq!(
            named("III_URL=ws://x:1 iii call 'approval::re'solve --json '{\"a\":\"b::c\"}'"),
            ["approval::resolve", "b::c"]
        );
        assert!(named("ls ws://x:1 a:b").is_empty());
    }

    /// In a repository under a folder named `iii`.
    const ORDINARY: [&str; 60] = [
        "cd ~/workspaces/iii",
        "cd /home/ana/iii/shop && git status --short",
        "git -C /home/ana/iii/shop log --oneline -5",
        "git -C ~/iii diff HEAD~1 -- 'src/*.rs'",
        "git commit -m \"fix(cart): a total of $5; it's (now) right\"",
        "git commit -m \"$(cat <<'EOF'\nfix: iii in the title\n\nIt was `null`; now $0.\nEOF\n)\"",
        "git add -A && git commit -qm 'iii: tests' && git push origin HEAD",
        "git log --format='%h %s' | head -n 20",
        "git worktree add ../iii-fix -b fix origin/main",
        "gh pr create --title \"Refund button\" --body \"Closes #12\"",
        "gh pr list --json number,title --jq '.[] | \"\\(.number) \\(.title)\"'",
        "ls -la iii",
        "ls ~/iii/*/Cargo.toml",
        "cat /home/ana/iii/README.md | head -50",
        "git ls-files '*.rs' | xargs wc -l | sort -n | tail -5",
        "grep -rl 'iii' src | xargs -I% sed -i 's/old/new/' %",
        "ssh \"$HOST\" ls -la *.log",
        "source \"$HOME/.cargo/env\" && bash \"$(git rev-parse --show-toplevel)/run.sh\"",
        "head -c 200 iii/package.json",
        "tail -f logs/iii.log",
        "sed -n '10,40p' iii/src/lib.rs",
        "sed -i 's/$old/$new/g; s/(a|b)/c/' src/iii.rs",
        "awk '{ print $1; total += $2 } END { print total }' iii.csv",
        "awk -F: '$3 > 1000 { print $1 }' /etc/passwd",
        "grep -r iii src",
        "grep -rnE '^(foo|b*r)$' iii/src --include='*.rs'",
        "rg -n \"fn (call|read)\\(\" src/iii",
        "rg '\\$\\{?iii' -g '*.sh'",
        "find . -name '*.iii' -not -path './target/*'",
        "find iii -type f -name '*.ts' -exec wc -l {} +",
        "find . -name '*.rs' | xargs grep -l iii",
        "find . -type f -print0 | xargs -0 -n 1 -I{} basename {}",
        "wc -l $(git ls-files '*.rs')",
        "for f in iii/*.json; do jq . \"$f\" > /dev/null || echo \"$f\"; done",
        "for i in $(seq 1 3); do echo \"$i\"; sleep 1; done",
        "while read -r line; do echo \"${line%%:*}\"; done < iii.txt",
        "if [ -f iii/.env ]; then echo yes; else echo no; fi",
        "if [[ -n $CI && $PWD == */iii ]]; then echo ci; fi",
        "[ \"$(git branch --show-current)\" = main ] && echo main",
        "case \"$1\" in *.md) echo doc ;; a|b) echo ab ;; *) echo other ;; esac",
        "x=$((1 + 2)); echo $x",
        "files=(iii/a.txt \"$HOME/b.txt\" *.md); echo \"${#files[@]}\"",
        "echo $HOME",
        "echo \"Total: $(wc -l < iii.txt) lines\" >> out.txt 2>&1",
        "export PATH=\"$HOME/iii/bin:$PATH\"",
        "FOO=$BAR cargo test -p iii -- --nocapture",
        "cargo test --all-features -- limits::shell",
        "RUST_LOG=debug cargo run -- --config iii.yaml",
        "npm run build --workspace=iii 2>&1 | tail -20",
        "pnpm --filter iii test",
        "node -e 'const a = [1,2].map(x => `${x}`); console.log(a)'",
        "python3 -c \"import json,sys; print(json.load(sys.stdin)['a'])\" < iii.json",
        "python3 - <<'EOF'\nimport os\nprint(f\"{os.getcwd()}/iii\")\nEOF",
        "cat > iii/config.yaml <<EOF\nname: $NAME\nport: ${PORT:-3000}\nEOF",
        "curl -s http://localhost:3111/health | jq '.status'",
        "docker compose -f iii/docker-compose.yml up -d",
        "mkdir -p iii/{src,tests} && touch iii/src/main.rs",
        "tar -czf iii.tar.gz iii && du -sh iii.tar.gz",
        "timeout 60 cargo build 2>&1 | grep -E 'error|warning' | sort | uniq -c",
        "kill -0 \"$(cat iii.pid)\" && echo up",
    ];
}
