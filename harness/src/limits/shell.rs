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

use std::net::{Ipv4Addr, Ipv6Addr};
use std::sync::OnceLock;

use serde_json::{Map, Value};
use url::{Host, Url};

use super::judged::CARRIERS;

mod does;
mod line;
mod opened;
mod programs;
mod texts;

use does::Does;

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
const ENGINE_VARIABLES: [&str; 3] = [ENGINE_URL, "III_ENGINE", "III_CALL_DEFAULTS"];
/// The one that it reads for that, where `--engine` doesn't say.
const ENGINE_URL: &str = "III_URL";

/// The address of this harness's engine.
static HERE: OnceLock<String> = OnceLock::new();

/// This harness speaks to the engine at `address`: a command that names it by
/// that calls this engine, like one that names none. Said once, at start.
pub fn speaks_to(address: &str) {
    let _ = HERE.set(address.to_string());
}

/// The port that the command line takes where an address says none.
const ENGINE_PORT: u16 = 49134;

/// What a call says of the engine that it goes to.
#[derive(Default)]
struct To<'a> {
    /// `--engine`, else what `III_URL` in front of the command says.
    engine: Option<&'a str>,
    /// `--address` and `--port`, its older spelling.
    address: Option<&'a str>,
    port: Option<&'a str>,
}

impl To<'_> {
    /// Whether that is the engine at `here`, as the command line reads it
    /// (`resolve_endpoint` of `engine/src/cli_call/mod.rs`, iii 0.28.2):
    /// `--address` and `--port` win, each over its own half of the engine's
    /// address. What nothing says is `here`'s, as in a call that says nothing.
    fn is(&self, here: &str) -> bool {
        if self.engine.or(self.address).or(self.port).is_none() {
            return true;
        }
        let here = place(here, None);
        let said = match self.engine {
            Some(engine) => place(engine, Some(ENGINE_PORT)),
            None => here.clone(),
        };
        let Some((host, port)) = said else {
            return false;
        };
        let port = match self.port.map(str::parse) {
            Some(Ok(port)) => port,
            Some(Err(_)) => return false,
            None => port,
        };
        let to = match self.address {
            Some(address) => place(&format!("ws://{address}:{port}"), None),
            None => Some((host, port)),
        };
        to == here
    }
}

/// The host and the port that an address names. Every way to write this
/// computer's own is one host, `None`. `unsaid`: its port, when it says none;
/// else its scheme's.
fn place(address: &str, unsaid: Option<u16>) -> Option<(Option<String>, u16)> {
    let url = Url::parse(address).ok()?;
    let v4 = |ip: Ipv4Addr| ip.is_loopback() || ip.is_unspecified();
    let v6 = |ip: Ipv6Addr| ip.is_loopback() || ip.is_unspecified();
    let own = match url.host()? {
        Host::Domain(name) => {
            let name = name.trim_end_matches('.');
            name == "localhost" || name.ends_with(".localhost")
        }
        Host::Ipv4(ip) => v4(ip),
        Host::Ipv6(ip) => v6(ip) || ip.to_ipv4_mapped().is_some_and(v4),
    };
    let host = (!own).then(|| url.host_str().unwrap_or_default().to_string());
    // `Url` leaves out a port that is the scheme's, also one that is written.
    let written = || {
        let (_, rest) = address.split_once("://")?;
        let authority = rest.split(['/', '?', '#']).next()?;
        authority.rsplit_once(':')?.1.trim_end().parse().ok()
    };
    let port = url.port().or_else(written).or(unsaid);
    Some((host, port.or(url.port_or_known_default())?))
}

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
    let words = alone(command.trim_matches([' ', '\t', '\n'])).unwrap_or_default();
    let said = |word: &String| {
        Some(
            word.strip_prefix(ENGINE_URL)?
                .strip_prefix('=')?
                .to_string(),
        )
    };
    let engines: Vec<String> = words.iter().map_while(said).collect();
    // One that is there and says nothing is as one that isn't there.
    let engine = engines.last().filter(|engine| !engine.trim().is_empty());
    match &words[engines.len()..] {
        [iii, args @ ..] if iii == "iii" => alone_with_iii(args, engine),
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

/// The calls a command makes with the command line, as far as they can be
/// read: wherever in it they stand, and whichever engine they go to.
pub fn calls(command: &str) -> Vec<Call> {
    Does::read(command).made
}

/// What stands after `iii call`, read for a function and what it is given even
/// where [`call`] can't tell what each word is. Each id in it may be the one.
fn loosely(args: &[&str]) -> Vec<Call> {
    match call(args, None) {
        Reading::Call(call) => return vec![call],
        Reading::Help => return Vec::new(),
        _ => {}
    }
    let json = args
        .iter()
        .enumerate()
        .find_map(|(at, arg)| match arg.strip_prefix("--json")? {
            "" => args.get(at + 1).copied(),
            value => value.strip_prefix('='),
        });
    let pair = |arg: &&&str| !arg.starts_with('-') && arg.contains('=') && Some(**arg) != json;
    let pairs: Vec<String> = args.iter().filter(pair).map(ToString::to_string).collect();
    // The bridge's own functions have no `::`.
    let id = |arg: &&&str| plain(arg) && (arg.contains("::") || CARRIERS.contains(*arg));
    let ids = args.iter().filter(id);
    ids.map(|id| Call {
        function_id: id.to_string(),
        namespace: None,
        json: json.map(str::to_string),
        pairs: pairs.clone(),
    })
    .collect()
}

/// `engine`: the address that its environment says.
fn alone_with_iii(args: &[String], engine: Option<&String>) -> Reading {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        ["-h" | "--help" | "-v" | "--version"] | ["help", ..] => Reading::Help,
        [subcommand, rest @ ..] if CALLS.contains(subcommand) => {
            call(rest, engine.map(String::as_str))
        }
        _ => Reading::Other,
    }
}

fn call(args: &[&str], engine: Option<&str>) -> Reading {
    let mut to = To {
        engine,
        ..To::default()
    };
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
            (
                "--json" | "--timeout-ms" | "-n" | "--namespace" | "--engine" | "--address"
                | "--port",
                value,
            ) => {
                // Clap takes no value that looks like an option after a space.
                let next = || args.next().filter(|next| !next.starts_with('-'));
                let Some(value) = value.or_else(next) else {
                    return Reading::Other;
                };
                match option {
                    "--json" => json = Some(value.to_string()),
                    "--timeout-ms" => {}
                    "--engine" => to.engine = Some(value),
                    "--address" => to.address = Some(value),
                    "--port" => to.port = Some(value),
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
    let here = HERE
        .get()
        .map_or(iii_sdk::DEFAULT_ENGINE_URL, String::as_str);
    match function_id {
        // Another engine's functions are not this conversation's.
        _ if !to.is(here) => Reading::Other,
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
    match Does::read(command) {
        Does { engine: true, .. } => Reading::Other,
        Does { calls: true, .. } => Reading::Tangled,
        Does { uses: true, .. } => Reading::Other,
        Does { unnamed: true, .. } => Reading::Unnamed,
        _ => Reading::Elsewhere,
    }
}

/// What may be the subcommand among the words `after` an `iii`: the first that
/// is no option, and before that one what may be an option's value.
fn subcommands<'a>(after: impl Iterator<Item = &'a str>) -> impl Iterator<Item = &'a str> {
    let (mut value, mut found) = (false, false);
    let words = after.map_while(move |word| {
        let option = word.starts_with('-');
        let said = (!found).then_some((!option).then_some(word));
        found |= !option && !value;
        value = option;
        said
    });
    words.flatten()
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
    for (name, value) in payload["env"].as_object().into_iter().flatten() {
        // `BASH_FUNC_ls%%` is a function of bash.
        let name = name.replace(|c: char| !c.is_ascii_alphanumeric(), "_");
        let value = quoted(value.as_str().unwrap_or_default());
        line = format!("{name}={value} {line}");
    }
    if let Some(stdin) = payload["stdin"].as_str() {
        line = format!("{line} <<< {}", quoted(stdin));
    }
    Some(line)
}

/// `iii`, or a path to it. A file system may read it in any case.
fn is_iii(word: &str) -> bool {
    line::program(word).eq_ignore_ascii_case("iii")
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
mod tests;
