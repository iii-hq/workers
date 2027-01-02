//! What of an agent's own config may be shown. Everything here answers from
//! what is known to be harmless: a value that is not on a list, in a place
//! that says what it is, or a file that exists is withheld, whether or not it
//! looks like a secret. A withheld value is never handed back, not even in
//! part.

use std::cell::Cell;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use url::{Host, Position, Url};

use crate::refs::looks_secret_name;

/// A value as the answer may hold it.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Shown {
    Plain(String),
    /// `${NAME}`: the variable's name. `true` when a default was dropped.
    Env(String, bool),
    Withheld,
}

/// Paths of an MCP endpoint that name no one's endpoint in particular.
const PATH_WORDS: [&str; 12] = [
    "api", "http", "mcp", "public", "readonly", "rpc", "server", "sse", "stream", "v1", "v2", "v3",
];
/// Programs whose first plain argument is a package to run.
const RUNNERS: [&str; 4] = ["npx", "bunx", "pnpx", "uvx"];
/// Their flags that take no value, so the package may still follow.
const RUNNER_SWITCHES: [&str; 6] = [
    "-y",
    "--yes",
    "-q",
    "--quiet",
    "--offline",
    "--prefer-offline",
];
/// Their flags whose value is a package.
const RUNNER_PACKAGES: [&str; 3] = ["-p", "--package", "--from"];
const ARGUMENT_WORDS: [&str; 10] = [
    "--", "dlx", "exec", "mcp", "run", "serve", "server", "start", "stdio", "tool",
];
/// How long a path may take to answer: on a dead disk it never does, and the
/// rest of the search waits.
const ANSWER: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 2 });
/// Claude Code's own path variables: no environment value stands behind them.
const BUILT_IN: [&str; 2] = ["CLAUDE_PROJECT_DIR", "CLAUDE_PLUGIN_ROOT"];

/// Sixteen or more letters and digits in a row, both among them: a key pasted
/// where a name belongs.
fn looks_random(text: &str) -> bool {
    text.split(|c: char| !c.is_ascii_alphanumeric()).any(|run| {
        run.len() >= 16
            && run.contains(|c: char| c.is_ascii_digit())
            && run.contains(|c: char| c.is_ascii_alphabetic())
    })
}

/// The name of an `env` entry: `^[A-Za-z_][A-Za-z0-9_]{0,127}$`, and not a key.
pub(super) fn is_variable(name: &str) -> bool {
    name.len() <= 128
        && name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !looks_random(name)
}

/// The name of a variable in a field that takes a bare name, such as Codex's
/// `bearer_token_env_var`. Upper case only: people put the token itself there.
pub(super) fn is_bare_variable(name: &str) -> bool {
    is_variable(name) && !name.contains(|c: char| c.is_ascii_lowercase())
}

pub(super) fn is_header(name: &str) -> bool {
    name.len() <= 64
        && name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        && !looks_random(name)
}

pub(super) fn is_field(name: &str) -> bool {
    (1..=40).contains(&name.len()) && name.chars().all(|c| c.is_ascii_alphabetic() || c == '_')
}

/// A server's name as its file has it, or `""` when it may be something else.
pub(super) fn server_name(name: &str) -> &str {
    let plain = (1..=64).contains(&name.len())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || " ._@/-".contains(c))
        && !looks_random(name);
    if plain { name } else { "" }
}

/// `${NAME}`, `${env:NAME}` or `${NAME:-default}` as the whole text.
fn reference(text: &str) -> Option<Shown> {
    let inner = text.strip_prefix("${")?.strip_suffix('}')?;
    let inner = inner.strip_prefix("env:").unwrap_or(inner);
    let (name, defaulted) = match inner.split_once(":-") {
        // More than one reference: `${A:-x}/${B}` ends in a brace too.
        Some((_, default)) if default.contains('}') => return None,
        Some((name, _)) => (name, true),
        None => (inner, false),
    };
    (is_variable(name) && !BUILT_IN.contains(&name)).then(|| Shown::Env(name.into(), defaulted))
}

/// The value of an `env` entry or a header: only a whole reference is shown,
/// and that there is none.
pub(super) fn value(text: &str) -> Shown {
    if text.is_empty() {
        return Shown::Plain(String::new());
    }
    reference(text).unwrap_or(Shown::Withheld)
}

/// Whether a path out of a file may be looked up. On Windows a path can name
/// another computer, and looking it up signs in there: only one that starts
/// on a drive and passes no link is safe. A project's own file says these.
pub(super) fn may_touch(path: &Path) -> bool {
    !cfg!(windows) || path.to_str().is_some_and(on_drive) && !passes_link(path)
}

/// `C:\…` or `C:/…`. Not `\\host\share`, `\\?\…` or `\\.\…`.
fn on_drive(text: &str) -> bool {
    matches!(text.as_bytes(), [drive, b':', b'\\' | b'/', ..] if drive.is_ascii_alphabetic())
}

/// Each part is looked at before the one behind it, so no link is followed.
/// Doubt is a link: a `..`, which Windows takes out before it looks, or a part
/// that cannot be read.
fn passes_link(path: &Path) -> bool {
    if path.components().any(|part| part == Component::ParentDir) {
        return true;
    }
    let mut parts: Vec<&Path> = path.ancestors().collect();
    parts.reverse();
    for part in parts {
        match part.symlink_metadata() {
            Ok(meta) if !meta.is_symlink() => {}
            Err(e) if e.kind() == ErrorKind::NotFound => return false,
            _ => return true,
        }
    }
    false
}

/// Looks up the paths of one search, until one does not answer: the others
/// may be on the same disk, and the rest of the search needs its time.
#[derive(Default)]
pub(super) struct Paths {
    gave_up: Cell<bool>,
}

impl Paths {
    /// Asks about an absolute path, on a thread nothing waits for. No answer
    /// in time is a no.
    fn ask(&self, text: &str, about: fn(&Path) -> bool) -> bool {
        let path = PathBuf::from(text);
        if self.gave_up.get() || !path.is_absolute() {
            return false;
        }
        let (tx, rx) = mpsc::channel();
        let asked = std::thread::Builder::new().spawn(move || {
            // Too late, nobody listens.
            let _ = tx.send(may_touch(&path) && about(&path));
        });
        if asked.is_err() {
            return false;
        }
        rx.recv_timeout(ANSWER).unwrap_or_else(|_| {
            self.gave_up.set(true);
            false
        })
    }

    /// An absolute path to something that exists is a path, not a secret.
    fn exists(&self, text: &str) -> bool {
        self.ask(text, Path::exists)
    }
}

pub(super) fn folder(text: &str, paths: &Paths) -> Shown {
    if paths.ask(text, Path::is_dir) {
        return Shown::Plain(text.into());
    }
    Shown::Withheld
}

/// A program by name, or by the path of a file that exists.
pub(super) fn command(text: &str, paths: &Paths) -> Shown {
    let name = text.len() <= 32
        && text.starts_with(|c: char| c.is_ascii_alphanumeric())
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._+-".contains(c))
        && !looks_random(text);
    if name || paths.exists(text) {
        return Shown::Plain(text.into());
    }
    Shown::Withheld
}

/// `-x`, or `--words-like-this`. A value stuck to its flag (`-pvalue`) is not
/// one.
fn is_flag(text: &str) -> bool {
    if let Some(long) = text.strip_prefix("--") {
        return long.len() <= 40
            && long.starts_with(|c: char| c.is_ascii_lowercase())
            && long.chars().all(|c| c.is_ascii_lowercase() || c == '-');
    }
    let mut short = text.chars();
    short.next() == Some('-')
        && short.next().is_some_and(|c| c.is_ascii_alphabetic())
        && short.next().is_none()
}

/// `name`, `@scope/name`, either with `@version`.
fn is_package(text: &str) -> bool {
    let word = |s: &str, extra: &str| {
        s.starts_with(|c: char| c.is_ascii_alphanumeric())
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || extra.contains(c))
    };
    let name = match text.strip_prefix('@') {
        Some(scoped) => match scoped.split_once('/') {
            Some((scope, name)) if word(scope, "._-") => name,
            _ => return false,
        },
        None => text,
    };
    let (name, version) = name.split_once('@').unwrap_or((name, "latest"));
    text.len() <= 100 && word(name, "._-") && word(version, ".-") && !looks_random(text)
}

/// Whether `text` is a flag whose name says that a secret follows it.
fn asks_secret(text: &str) -> bool {
    text.starts_with('-') && looks_secret_name(text.trim_start_matches('-'))
}

/// Each argument with the label its input gets when it is withheld. `None`
/// is one that is not text.
pub(super) fn arguments(
    program: &str,
    args: &[Option<&str>],
    paths: &Paths,
) -> Vec<(Shown, String)> {
    let program = Path::new(program).file_name().and_then(|n| n.to_str());
    // Only until something other than a known switch came: past an unknown
    // flag, the next argument may be its value.
    let mut before_package = program.is_some_and(|p| RUNNERS.contains(&p));
    // The argument before, when it is shown: a label never names another.
    let mut previous: Option<&str> = None;
    let mut out = Vec::with_capacity(args.len());
    for (i, arg) in args.iter().enumerate() {
        let text = arg.unwrap_or_default();
        let names_package = previous.is_some_and(|p| RUNNER_PACKAGES.contains(&p));
        let shown = if let Some(shown) = reference(text) {
            before_package = false;
            shown
        } else if previous.is_some_and(asks_secret) {
            before_package = false;
            Shown::Withheld
        } else if before_package
            && (RUNNER_SWITCHES.contains(&text) || RUNNER_PACKAGES.contains(&text))
        {
            Shown::Plain(text.into())
        } else if before_package && is_package(text) {
            before_package = names_package;
            Shown::Plain(text.into())
        } else {
            before_package = false;
            if is_flag(text) || ARGUMENT_WORDS.contains(&text) || paths.exists(text) {
                Shown::Plain(text.into())
            } else if text.starts_with("https://") || text.starts_with("http://") {
                endpoint(text).0
            } else {
                Shown::Withheld
            }
        };
        let label = argument_label(i, text, previous);
        previous = matches!(shown, Shown::Plain(_)).then_some(text);
        out.push((shown, label));
    }
    out
}

/// Where the argument is, and never what it is.
fn argument_label(i: usize, text: &str, previous: Option<&str>) -> String {
    let n = i + 1;
    if let Some((flag, _)) = text.split_once('=')
        && is_flag(flag)
        && !previous.is_some_and(asks_secret)
    {
        return format!("Argument {n}, the whole {flag}=…");
    }
    match previous.filter(|p| is_flag(p)) {
        Some(flag) => format!("Argument {n}, after {flag}"),
        None => format!("Argument {n}"),
    }
}

/// An endpoint, and where it is when the whole of it is withheld.
pub(super) fn endpoint(text: &str) -> (Shown, Option<String>) {
    if let Some(shown) = reference(text) {
        return (shown, None);
    }
    let Ok(url) = Url::parse(text) else {
        return (Shown::Withheld, None);
    };
    // A user name or password with a `/`, `?` or `#` in it ends the host there:
    // what reads as the host is then a part of it, and the `@` comes later.
    if !matches!(url.scheme(), "http" | "https") || url[Position::AfterPort..].contains('@') {
        return (Shown::Withheld, None);
    }
    let Some((host, whole)) = host(&url) else {
        return (Shown::Withheld, None);
    };
    let plain = whole
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
        && url
            .path()
            .split('/')
            .all(|part| part.is_empty() || PATH_WORDS.contains(&part));
    if plain {
        return (Shown::Plain(url.into()), None);
    }
    let port = url.port().map(|p| format!(":{p}")).unwrap_or_default();
    (
        Shown::Withheld,
        Some(format!("{}://{host}{port}/…", url.scheme())),
    )
}

/// The host, and whether that is all of it: some services put a key or random
/// words in a subdomain, so of a longer name only one or two plain words per
/// part and the last two parts are shown.
fn host(url: &Url) -> Option<(String, bool)> {
    let domain = match url.host()? {
        Host::Domain(domain) => domain,
        Host::Ipv4(ip) => return Some((ip.to_string(), true)),
        Host::Ipv6(ip) => return Some((format!("[{ip}]"), true)),
    };
    // A template (`https://${HOST}/mcp`) parses as a name too.
    let name = |c: char| c.is_ascii_alphanumeric() || c == '.' || c == '-';
    if !domain.chars().all(name) || looks_random(domain) {
        return None;
    }
    let parts: Vec<&str> = domain.split('.').collect();
    let hidden = parts.len().saturating_sub(2);
    let word = |part: &&str| {
        part.split('-').count() <= 2
            && part
                .split('-')
                .all(|w| (1..=12).contains(&w.len()) && w.chars().all(|c| c.is_ascii_lowercase()))
    };
    if parts[..hidden].iter().all(word) {
        return Some((domain.into(), true));
    }
    Some((format!("….{}", parts[hidden..].join(".")), false))
}

#[cfg(test)]
mod tests;
