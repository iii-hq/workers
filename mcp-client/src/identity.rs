//! Which server stands behind a name: where it comes from, and nothing else.
//!
//! A server over the network is its address (scheme, host, port and path), a
//! program is its command, found on `PATH`, with its arguments and its working
//! folder. Tokens, headers, the environment and the version of a package don't
//! count, so a new key or an update leaves the same server. It is not the
//! fingerprint, which covers everything an operator approves.

use ring::hmac::{Key, sign};
use serde_json::{Value, json};
use url::Url;

use crate::config::{Entry, Transport};
use crate::refs::{Resolved, Text};

/// HMAC-SHA-256 hex with this installation's own key
/// ([`crate::identity_key`]). `None` when the address can't be read.
/// `program` is the file a program's command runs ([`crate::stdio::program`]).
pub fn identity(key: &Key, entry: &Entry, resolved: &Resolved, program: &str) -> Option<String> {
    let of = match &entry.transport {
        Transport::Http(http) => {
            let url = Url::parse(&resolved.text(&http.url)).ok()?;
            json!([
                "http",
                url.scheme(),
                url.host_str()?,
                url.port_or_known_default(),
                url.path()
            ])
        }
        Transport::Stdio(stdio) => {
            let args: Vec<String> = stdio.args.iter().map(as_written).collect();
            json!([
                "stdio",
                program,
                without_version(&stdio.command, args),
                stdio.cwd.as_ref().map(|folder| folder.to_string_lossy())
            ])
        }
    };
    Some(hash(key, &of))
}

fn hash(key: &Key, of: &Value) -> String {
    let tag = sign(key, of.to_string().as_bytes());
    tag.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

/// A reference counts as the reference, so a new token changes nothing.
fn as_written(text: &Text) -> String {
    match text {
        Text::Literal(text) => text.clone(),
        Text::Ref(reference) => reference.to_string(),
    }
}

/// Options of the starters that take the next argument, which is no package.
const NODE_TAKES_ONE: [&str; 12] = [
    "-c",
    "--call",
    "--cache",
    "--globalconfig",
    "--loglevel",
    "--node-options",
    "--prefix",
    "--registry",
    "--script-shell",
    "--userconfig",
    "-w",
    "--workspace",
];
const PYTHON_TAKES_ONE: [&str; 16] = [
    "-p",
    "--python",
    "-w",
    "--with",
    "--with-editable",
    "--with-requirements",
    "-c",
    "--constraints",
    "--cache-dir",
    "--default-index",
    "--directory",
    "--env-file",
    "--index",
    "--index-url",
    "--extra-index-url",
    "--project",
];

/// The arguments with the version taken off the package that a known starter
/// (`npx`, `bunx`, `pnpm dlx`, `uvx`) runs.
fn without_version(command: &str, mut args: Vec<String>) -> Vec<String> {
    let starter = command.rsplit(['/', '\\']).next().unwrap_or(command);
    let starter = starter.trim_end_matches(".cmd").trim_end_matches(".exe");
    let (first, names_it, takes_one): (_, &[&str], &[&str]) = match starter {
        "npx" | "bunx" => (0, &["-p", "--package"], &NODE_TAKES_ONE),
        "pnpm" if args.first().is_some_and(|arg| arg == "dlx") => (1, &["--package"], &[]),
        "uvx" => (0, &["--from"], &PYTHON_TAKES_ONE),
        _ => return args,
    };
    let bare: fn(&str) -> &str = if starter == "uvx" {
        bare_python
    } else {
        bare_node
    };
    let mut at = first;
    while at < args.len() {
        let arg = args[at].clone();
        if names_it.contains(&arg.as_str()) {
            at += 1;
            if let Some(package) = args.get_mut(at) {
                *package = bare(package).to_string();
            }
        } else if let Some((name, package)) = arg.split_once('=')
            && names_it.contains(&name)
        {
            args[at] = format!("{name}={}", bare(package));
        } else if takes_one.contains(&arg.as_str()) {
            at += 1;
        } else if !arg.starts_with('-') {
            // The package itself. What follows is the program's own.
            args[at] = bare(&arg).to_string();
            break;
        }
        at += 1;
    }
    args
}

/// `@garden/mcp@1.3.0` without `@1.3.0`. Anything else after the `@`, such as
/// `npm:other`, can be another package, so it stays.
fn bare_node(package: &str) -> &str {
    match package.rfind('@') {
        Some(at) if at > 0 && is_version(&package[at + 1..]) => &package[..at],
        _ => package,
    }
}

/// `garden-mcp==1.3.0`, `garden-mcp>=1.2` or `garden-mcp@latest` without what
/// says the version.
fn bare_python(package: &str) -> &str {
    match package.find(['=', '<', '>', '~', '!']) {
        Some(at) if at > 0 && is_version(&package[at..]) => package[..at].trim_end(),
        Some(_) => package,
        None => bare_node(package),
    }
}

/// A version, a range or a plain tag such as `latest`; no address, no file and
/// no other package.
fn is_version(text: &str) -> bool {
    let plain = |c: char| c.is_ascii_alphanumeric() || " .^~<>=*|+-_,!".contains(c);
    if text.is_empty() || !text.chars().all(plain) {
        return false;
    }
    let numbered = text
        .trim_start_matches(|c: char| " ^~<>=!v".contains(c))
        .starts_with(|c: char| c.is_ascii_digit() || c == '*');
    let tag = text.starts_with(|c: char| c.is_ascii_alphabetic())
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    let file = [".tgz", ".tar", ".tar.gz", ".whl", ".zip"]
        .iter()
        .any(|end| text.to_ascii_lowercase().ends_with(end));
    (numbered || tag) && !file
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::check_entry;

    fn of(raw: Value) -> String {
        with(raw, &Resolved::default()).expect("an identity")
    }

    fn with(raw: Value, resolved: &Resolved) -> Option<String> {
        keyed(b"one", raw, resolved)
    }

    fn keyed(key: &[u8], raw: Value, resolved: &Resolved) -> Option<String> {
        let entry = check_entry("garden", &raw, true).entry.expect("an entry");
        let key = Key::new(ring::hmac::HMAC_SHA256, key);
        let command = raw["command"].as_str().unwrap_or_default();
        identity(&key, &entry, resolved, command)
    }

    #[test]
    fn another_installations_key_gives_another_hash() {
        let raw = json!({ "url": "https://garden.example/mcp" });
        let of = |key: &[u8]| keyed(key, raw.clone(), &Resolved::default()).unwrap();
        assert_eq!(of(b"one"), of(b"one"));
        assert_ne!(of(b"one"), of(b"two"));
        assert_eq!(of(b"one").len(), 64);
    }

    #[test]
    fn an_address_is_its_scheme_host_port_and_path() {
        let garden = of(json!({ "url": "https://garden.example/mcp" }));
        for same in [
            json!({ "url": "https://garden.example:443/mcp" }),
            json!({ "url": "https://garden.example/mcp?team=2" }),
            json!({ "url": "https://garden.example/mcp", "headers": { "X-Team": "2" } }),
            json!({ "url": "https://garden.example/mcp",
                "auth": { "type": "bearer", "token": "secret://GARDEN" } }),
        ] {
            assert_eq!(of(same.clone()), garden, "{same}");
        }
        for other in [
            "https://garden.example/other",
            "https://garden.example:8443/mcp",
            "https://other.example/mcp",
            "http://127.0.0.1/mcp",
        ] {
            assert_ne!(of(json!({ "url": other })), garden, "{other}");
        }
    }

    #[test]
    fn an_address_kept_as_a_secret_counts_by_what_it_holds() {
        let raw = json!({ "url": "secret://GARDEN_URL" });
        let holds = |url: &str| Resolved {
            values: [("secret://GARDEN_URL".to_string(), url.to_string())].into(),
        };
        let garden = with(raw.clone(), &holds("https://garden.example/mcp"));
        assert_eq!(
            garden.as_deref(),
            Some(of(json!({ "url": "https://garden.example/mcp" })).as_str())
        );
        assert_ne!(
            with(raw.clone(), &holds("https://other.example/mcp")),
            garden
        );
        // Nobody can say who it is.
        assert_eq!(with(raw, &Resolved::default()), None);
    }

    #[test]
    fn a_new_version_is_the_same_program() {
        for (command, one, others) in [
            (
                "npx",
                vec!["-y", "garden-mcp", "--beds"],
                vec![
                    vec!["-y", "garden-mcp@1.2.0", "--beds"],
                    vec!["-y", "garden-mcp@^1.2", "--beds"],
                    vec!["-y", "garden-mcp@>=1.2", "--beds"],
                    vec!["-y", "garden-mcp@latest", "--beds"],
                ],
            ),
            (
                "npx",
                vec!["-p", "@garden/mcp", "garden"],
                vec![
                    vec!["-p", "@garden/mcp@1.3.0", "garden"],
                    vec!["-p", "@garden/mcp@v2", "garden@2"],
                ],
            ),
            (
                "npx",
                vec!["--cache", "/tmp/cache", "garden-mcp"],
                vec![vec!["--cache", "/tmp/cache", "garden-mcp@1.3.0"]],
            ),
            (
                "uvx",
                vec!["--index-url", "https://pypi.example", "garden-mcp"],
                vec![vec![
                    "--index-url",
                    "https://pypi.example",
                    "garden-mcp==1.3.0",
                ]],
            ),
            (
                "npx",
                vec!["--package=@garden/mcp", "garden"],
                vec![vec!["--package=@garden/mcp@1.3.0", "garden"]],
            ),
            (
                "pnpm",
                vec!["dlx", "garden-mcp"],
                vec![vec!["dlx", "garden-mcp@1.3.0-beta.1"]],
            ),
            (
                "uvx",
                vec!["--python", "3.12", "garden-mcp"],
                vec![
                    vec!["--python", "3.12", "garden-mcp==1.3.0"],
                    vec!["--python", "3.12", "garden-mcp>=1.2,<2"],
                    vec!["--python", "3.12", "garden-mcp@latest"],
                ],
            ),
        ] {
            let same = of(json!({ "command": command, "args": one }));
            for args in others {
                let it = json!({ "command": command, "args": args });
                assert_eq!(of(it.clone()), same, "{it}");
            }
        }
        // The environment is not the server.
        let plain = of(json!({ "command": "npx", "args": ["garden-mcp"] }));
        assert_eq!(
            of(json!({ "command": "npx", "args": ["garden-mcp"], "env": { "GARDEN": "2" } })),
            plain
        );
    }

    #[test]
    fn another_folder_is_another_server() {
        let run = json!({ "command": "node", "args": ["server.js"] });
        let within = |folder: &str| {
            let mut run = run.clone();
            // Absolute on Windows too.
            let drive = if cfg!(windows) { "C:" } else { "" };
            run["cwd"] = json!(format!("{drive}{folder}"));
            of(run)
        };
        assert_eq!(within("/srv/garden"), within("/srv/garden"));
        assert_ne!(within("/srv/garden"), within("/srv/other"));
        assert_ne!(within("/srv/garden"), of(run.clone()));
    }

    #[test]
    fn another_package_is_another_server() {
        let garden = of(json!({ "command": "npx", "args": ["garden-mcp@1.3.0"] }));
        for args in [
            vec!["other-mcp@1.3.0"],
            vec!["garden-mcp@npm:other-package"],
            vec!["garden-mcp@npm:other-package@1.3.0"],
            vec!["garden-mcp@github:other/garden-mcp"],
            vec!["garden-mcp@https://other.example/garden.tgz"],
            vec!["garden-mcp@1.3.0.tgz"],
            vec!["garden-mcp@1.3.0", "--beds"],
            // A version in the program's own arguments is its own.
            vec!["garden-mcp", "soil@2"],
            vec!["garden-mcp", "soil@3"],
        ] {
            let it = json!({ "command": "npx", "args": args });
            assert_ne!(of(it.clone()), garden, "{it}");
        }
        assert_ne!(
            of(json!({ "command": "npx", "args": ["garden-mcp", "soil@2"] })),
            of(json!({ "command": "npx", "args": ["garden-mcp", "soil@3"] }))
        );
        // A starter nobody knows: its text counts whole.
        assert_ne!(
            of(json!({ "command": "node", "args": ["garden@1"] })),
            of(json!({ "command": "node", "args": ["garden@2"] }))
        );
        assert_ne!(
            of(json!({ "command": "bunx", "args": ["garden-mcp"] })),
            garden
        );
        // Another value of an option is another call of the starter.
        assert_ne!(
            of(
                json!({ "command": "npx", "args": ["--registry", "https://a.example", "garden-mcp"] })
            ),
            of(
                json!({ "command": "npx", "args": ["--registry", "https://b.example", "garden-mcp"] })
            )
        );
    }

    #[test]
    fn a_token_written_as_a_reference_can_change() {
        let args = json!({ "command": "node", "args": ["server.js", "secret://TOKEN"] });
        let holds = |value: &str| Resolved {
            values: [("secret://TOKEN".to_string(), value.to_string())].into(),
        };
        assert_eq!(with(args.clone(), &holds("a")), with(args, &holds("b")));
    }
}
