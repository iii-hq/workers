//! The agent CLIs the worker knows, and the entries it makes for the ones
//! installed on the agent PATH. A person's own entry always wins: a built-in
//! is skipped when an entry has its key or runs the same command, file or
//! package.

use crate::config::{AgentEntry, RawConfig, Settings};
use crate::process::is_executable;
use serde_json::Value;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// One known agent CLI: its entry's key and name, and how it speaks ACP.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Builtin {
    pub key: &'static str,
    pub name: &'static str,
    pub command: &'static str,
    pub args: &'static [&'static str],
    /// How to run the agent when `command` is not found.
    pub fallback: Option<Fallback>,
    /// Set with `III_URL` when the agent is told about the `iii` command line
    /// tool (`iii_cli`), under the entry's own `env`.
    pub iii_cli_env: &'static [(&'static str, &'static str)],
}

/// The agent's npm package, run through `npx`, when the row's command is not
/// found but `needs` and `npx` are. `npx` downloads the package the first time.
/// With `needs` found and neither the command nor `npx`, the entry runs
/// nothing and says `missing`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fallback {
    /// Its presence makes the fallback apply; a recheck watches its file.
    pub needs: &'static str,
    /// The package with its exact version.
    pub package: &'static str,
    /// Earlier package and executable names of the same adapter: an entry
    /// that runs one of them hides the row too.
    pub earlier: &'static [&'static str],
    /// A variable only this adapter reads: an entry whose `env` sets it runs
    /// the adapter, whatever its command.
    pub env: &'static str,
    /// What to install, for an entry found with `needs` alone.
    pub missing: &'static str,
}

/// The Claude Code ACP adapter, pinned to the version verified live.
pub const CLAUDE_ACP: &str = "@agentclientprotocol/claude-agent-acp@0.114.0";

/// The detail of Claude Code found with `claude` alone.
pub const CLAUDE_ACP_MISSING: &str = "Claude Code needs its ACP adapter. Download the `claude-agent-acp` archive for this computer from \
     https://github.com/agentclientprotocol/claude-agent-acp/releases, unpack it into its own folder, and put a symlink to \
     its `claude-agent-acp` in a folder on the PATH.";

/// The Codex ACP adapter, pinned to its latest version; not run live yet.
pub const CODEX_ACP: &str = "@agentclientprotocol/codex-acp@2.13.0";

/// The detail of Codex found with `codex` alone.
pub const CODEX_ACP_MISSING: &str = "Codex needs its ACP adapter. Install it with `npm install -g @agentclientprotocol/codex-acp`, \
     which puts `codex-acp` on the PATH, or install Node.js so that `npx` can run it.";

/// Codex runs commands in a sandbox with no network by default, where
/// `iii call` cannot reach the engine, and a `shell_environment_policy` that
/// does not inherit everything (`inherit = "core"`) drops `III_URL` from the
/// shell, so `iii` would address the default engine. `"{III_URL}"` is
/// replaced with the engine address (`process::child_env`).
pub const CODEX_III_CLI_ENV: &[(&str, &str)] = &[(
    "CODEX_CONFIG",
    r#"{"sandbox_workspace_write":{"network_access":true},"shell_environment_policy":{"set":{"III_URL":"{III_URL}"}}}"#,
)];

pub const NPX: &str = "npx";

/// `npx` without a prompt to install the package. `--prefix` makes npm take
/// `prefix` as the project, so it reads no `.npmrc` or `node_modules` of the
/// working folder or the folders above it, which other accounts may write.
pub fn fallback_args(fallback: &Fallback, prefix: &str) -> Vec<String> {
    vec![
        format!("--prefix={prefix}"),
        "-y".to_string(),
        fallback.package.to_string(),
    ]
}

/// The folder npm installs `npx` into: the parent of `npx`'s folder (`/usr`
/// for `/usr/bin/npx`), npm's own global prefix when `node` sits beside
/// `npx`. Whoever can write there can already replace `npx`.
fn npx_prefix(npx: &Path) -> &Path {
    npx.ancestors().nth(2).unwrap_or(Path::new("/"))
}

/// The package of `package`, without its version: `@scope/name@1.2.3` is
/// `@scope/name`; the first `@` starts the scope.
pub fn package_name(package: &str) -> &str {
    match package.rsplit_once('@') {
        Some((name, _)) if !name.is_empty() => name,
        _ => package,
    }
}

/// The fallback of `entry`'s row in `table`, when `entry` is the built-in
/// that runs it through `npx`.
pub fn fallback_of(table: &[Builtin], entry: &AgentEntry) -> Option<Fallback> {
    let fallback = table.iter().find(|r| r.key == entry.key)?.fallback?;
    let runs_it = entry.args.last().map(String::as_str) == Some(fallback.package);
    (entry.builtin && runs_it).then_some(fallback)
}

/// The fallback's `missing` when `entry` is the built-in of a row found with
/// its fallback's `needs` alone: it runs the row's command by name, which a
/// found built-in never does, and must not be started.
pub fn missing_adapter(table: &[Builtin], entry: &AgentEntry) -> Option<&'static str> {
    let row = table.iter().find(|r| r.key == entry.key)?;
    (entry.builtin && entry.command == row.command).then_some(row.fallback?.missing)
}

/// The `iii_cli_env` of `entry`'s row in `table`, when `entry` is that built-in.
pub fn iii_cli_env(
    table: &[Builtin],
    entry: &AgentEntry,
) -> &'static [(&'static str, &'static str)] {
    let row = table.iter().find(|r| entry.builtin && r.key == entry.key);
    row.map_or(&[], |r| r.iii_cli_env)
}

/// The command line a built-in runs, with its arguments; for an entry of the
/// person's the command alone, as its arguments may hold a secret.
pub fn command_line(entry: &AgentEntry) -> String {
    if !entry.builtin {
        return entry.command.clone();
    }
    std::iter::once(entry.command.as_str())
        .chain(entry.args.iter().map(String::as_str))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The agent CLIs the worker knows, in the README's order: three verified
/// live, the others from the ACP registry.
pub const BUILTINS: &[Builtin] = &[
    row("antigravity", "Antigravity", "agy", &["acp"]),
    row("opencode", "OpenCode", "opencode", &["acp"]),
    Builtin {
        fallback: Some(Fallback {
            needs: "claude",
            package: CLAUDE_ACP,
            earlier: &["@zed-industries/claude-code-acp", "claude-code-acp"],
            env: "CLAUDE_CODE_EXECUTABLE",
            missing: CLAUDE_ACP_MISSING,
        }),
        ..row("claude", "Claude Code", "claude-agent-acp", &[])
    },
    row("auggie", "Auggie CLI", "auggie", &["--acp"]),
    row("autohand", "Autohand Code", "autohand", &["--acp"]),
    row("cline", "Cline", "cline", &["--acp"]),
    row("codebuddy", "Codebuddy Code", "codebuddy", &["--acp"]),
    Builtin {
        fallback: Some(Fallback {
            needs: "codex",
            package: CODEX_ACP,
            earlier: &["@zed-industries/codex-acp"],
            env: "CODEX_PATH",
            missing: CODEX_ACP_MISSING,
        }),
        iii_cli_env: CODEX_III_CLI_ENV,
        ..row("codex", "Codex", "codex-acp", &[])
    },
    row("copilot", "GitHub Copilot", "copilot", &["--acp"]),
    row("corust", "Corust Agent", "corust-agent-acp", &[]),
    row("crow", "crow-cli", "crow-cli", &["acp"]),
    row("cursor", "Cursor", "cursor-agent", &["acp"]),
    row("devin", "Devin", "devin", &["acp"]),
    row("dimcode", "DimCode", "dimcode", &["acp"]),
    row("dirac", "Dirac", "dirac", &["--acp"]),
    row(
        "droid",
        "Factory Droid",
        "droid",
        &["exec", "--output-format", "acp-daemon"],
    ),
    row("gemini", "Gemini CLI", "gemini", &["--acp"]),
    row("glm-acp", "GLM ACP Agent", "glm-acp-agent", &[]),
    row("goose", "goose", "goose", &["acp"]),
    row("grok", "Grok Build", "grok", &["agent", "stdio"]),
    row("harn", "Harn", "harn", &["serve", "acp"]),
    row("junie", "Junie", "junie", &["--acp=true"]),
    row("kilo", "Kilo", "kilo", &["acp"]),
    row("kimchi", "Kimchi", "kimchi", &["--mode", "acp"]),
    row("kimi", "Kimi Code", "kimi", &["acp"]),
    row("kiro", "Kiro CLI", "kiro-cli", &["acp"]),
    row("minimax", "MiniMax Code", "code-acp", &["acp"]),
    row("qoder", "Qoder CLI", "qodercli", &["--acp"]),
    row(
        "qwen",
        "Qwen Code",
        "qwen",
        &["--acp", "--experimental-skills"],
    ),
    row("stakpak", "Stakpak", "stakpak", &["acp"]),
    row("vibe", "Mistral Vibe", "vibe-acp", &[]),
];

const fn row(
    key: &'static str,
    name: &'static str,
    command: &'static str,
    args: &'static [&'static str],
) -> Builtin {
    Builtin {
        key,
        name,
        command,
        args,
        fallback: None,
        iii_cli_env: &[],
    }
}

/// A row's executable found on the agent PATH.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub key: &'static str,
    /// The file the entry runs: the row's command, or `npx` for its fallback;
    /// the row's bare command when only `needs` was found ([`Found::runs_nothing`]).
    pub path: PathBuf,
    /// The canonical path of the file a recheck watches: `path`, or the
    /// fallback's `needs`.
    pub canonical: Option<PathBuf>,
    /// Length and modified time of that file, through its symlinks.
    pub stamp: Option<(u64, SystemTime)>,
    /// Found through the row's fallback.
    pub fallback: bool,
}

impl Found {
    /// Found with the fallback's `needs` alone: the entry has nothing to run.
    pub fn runs_nothing(&self) -> bool {
        self.path.is_relative()
    }
}

/// For each row, in table order, the first absolute agent PATH entry holding
/// an executable file of that name; else, for a row with a fallback whose
/// `needs` is found, `npx`, or the row's bare command without it. Relative and empty entries would resolve in a
/// conversation's folder, so they are not searched.
pub fn detect(table: &[Builtin], agent_path: Option<&str>) -> Vec<Found> {
    let dirs = absolute_dirs(agent_path);
    let found = |key, path: PathBuf, watched: &Path, fallback| {
        let canonical = std::fs::canonicalize(watched).ok();
        let stamp = std::fs::metadata(watched)
            .ok()
            .and_then(|m| Some((m.len(), m.modified().ok()?)));
        Found {
            key,
            path,
            canonical,
            stamp,
            fallback,
        }
    };
    table
        .iter()
        .filter_map(|row| {
            if let Some(path) = find(&dirs, row.command) {
                return Some(found(row.key, path.clone(), &path, false));
            }
            let needs = find(&dirs, row.fallback?.needs)?;
            let npx = find(&dirs, NPX).unwrap_or_else(|| PathBuf::from(row.command));
            Some(found(row.key, npx, &needs, true))
        })
        .collect()
}

/// The files the raw `agents` commands run, canonicalized: a bare name looked
/// up as [`detect`] does, an absolute path as it is. Others are skipped.
pub fn declared_files(raw: &RawConfig, agent_path: Option<&str>) -> Vec<PathBuf> {
    let dirs = absolute_dirs(agent_path);
    raw_commands(raw)
        .filter_map(|c| {
            let file = if Path::new(c).is_absolute() {
                PathBuf::from(c)
            } else if !c.contains('/') {
                find(&dirs, c)?
            } else {
                return None;
            };
            std::fs::canonicalize(file).ok()
        })
        .collect()
}

/// Adds the built-in entries to `settings`, which `parse` made from `raw`.
/// A row is skipped when a raw entry (enabled, disabled or invalid) has its
/// key, runs its command by name, found path, canonical path or file name,
/// or runs its fallback's adapter another way ([`runs_adapter`]), or when
/// `declared` (from [`declared_files`]) holds its file. Found through the
/// fallback, the found path and file do not count: `npx` runs other things
/// too. A built-in of `old` that was not found again stays when `keep` says
/// so and the configuration does not skip it; so does one that runs the
/// row's command while only its fallback is found.
pub fn merge(
    settings: &mut Settings,
    raw: &RawConfig,
    table: &[Builtin],
    found: &[Found],
    declared: &[PathBuf],
    old: &Settings,
    keep: &dyn Fn(&AgentEntry) -> bool,
) {
    if !settings.auto_detect {
        return;
    }
    let raw_agents = raw.0.get("agents").and_then(Value::as_object);
    let has_key = |key: &str| raw_agents.is_some_and(|a| a.contains_key(key));
    let commands: Vec<&str> = raw_commands(raw).collect();
    let mut added: Vec<&Path> = Vec::new();
    // Found but skipped for an entry of the person's: never kept from `old`.
    let mut skipped: Vec<&str> = Vec::new();
    for found in found {
        let Some(row) = table.iter().find(|r| r.key == found.key) else {
            continue;
        };
        // Through the fallback, `canonical` is the file of `needs`, not one it runs.
        let canonical = found.canonical.as_deref().filter(|_| !found.fallback);
        let same_command = commands.iter().any(|c| {
            (!found.fallback && Some(*c) == found.path.to_str())
                || Some(*c) == canonical.and_then(Path::to_str)
                || runs_by_name(c, row)
        });
        let same_file =
            canonical.is_some_and(|f| declared.iter().any(|d| d == f) || added.contains(&f));
        let Some(path) = found.path.to_str() else {
            continue;
        };
        if has_key(row.key) || same_command || same_file || runs_adapter(raw, row, declared) {
            skipped.push(row.key);
            continue;
        }
        // The adapter or `npx` missing for a moment (mid reinstall) must not
        // move a live entry to another form and back: the loop below keeps it.
        let other_form = |e: &AgentEntry| found.runs_nothing() || fallback_of(table, e).is_none();
        if found.fallback
            && old
                .agents
                .get(row.key)
                .is_some_and(|e| e.builtin && other_form(e) && keep(e))
        {
            continue;
        }
        added.extend(canonical);
        let args = match row
            .fallback
            .filter(|_| found.fallback && !found.runs_nothing())
        {
            // `path` is UTF-8, so its ancestors are too.
            Some(fallback) => {
                let prefix = npx_prefix(Path::new(path)).to_str().unwrap_or("/");
                fallback_args(&fallback, prefix)
            }
            None => row.args.iter().map(|a| a.to_string()).collect(),
        };
        settings.agents.insert(
            row.key.to_string(),
            AgentEntry {
                key: row.key.to_string(),
                name: row.name.to_string(),
                command: path.to_string(),
                args,
                env: Default::default(),
                mode: None,
                cwd: None,
                disabled: false,
                builtin: true,
            },
        );
    }
    for (key, entry) in &old.agents {
        if !entry.builtin
            || settings.agents.contains_key(key)
            || has_key(key)
            || skipped.contains(&key.as_str())
            || !keep(entry)
        {
            continue;
        }
        let row = table.iter().find(|r| r.key == key.as_str());
        let fallback = fallback_of(table, entry).is_some();
        let file_name = Path::new(&entry.command).file_name();
        let declared = commands.iter().any(|c| {
            let same = !fallback && (*c == entry.command || Path::new(c).file_name() == file_name);
            same || row.is_some_and(|r| runs_by_name(c, r))
        }) || row.is_some_and(|r| runs_adapter(raw, r, declared));
        if !declared {
            settings.agents.insert(key.clone(), entry.clone());
        }
    }
}

/// True when `command`'s file name is `row`'s command, or an earlier name of
/// its fallback's adapter.
fn runs_by_name(command: &str, row: &Builtin) -> bool {
    let earlier = row.fallback.map_or(&[][..], |f| f.earlier);
    let name = Path::new(command).file_name();
    std::iter::once(&row.command)
        .chain(earlier)
        .any(|n| name == Some(OsStr::new(n)))
}

/// True when a raw entry, valid or not, runs the adapter of `row`'s fallback
/// another way than by its command's name: its `args` name the package or an
/// earlier name ([`names_package`]), its `env` sets the adapter's variable,
/// or one of `declared` lies in the package's folder.
fn runs_adapter(raw: &RawConfig, row: &Builtin, declared: &[PathBuf]) -> bool {
    let Some(fallback) = row.fallback else {
        return false;
    };
    let names: Vec<&str> = std::iter::once(package_name(fallback.package))
        .chain(fallback.earlier.iter().copied())
        .collect();
    let in_args = |v: &Value| {
        v.get("args")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .any(|a| names.iter().any(|n| names_package(a, n)))
    };
    let in_env = |v: &Value| {
        v.get("env")
            .and_then(Value::as_object)
            .is_some_and(|e| e.contains_key(fallback.env))
    };
    let in_folder = |d: &PathBuf| {
        d.to_str()
            .is_some_and(|d| names.iter().any(|n| d.contains(&format!("/{n}/"))))
    };
    raw_entries(raw).any(|v| in_args(v) || in_env(v)) || declared.iter().any(in_folder)
}

/// True when `arg` names the package `name`, with or without a version: as
/// it is, after an `=` (`--package=<name>`) or `npm:` (an alias), or as a
/// folder in a path (`…/node_modules/<name>/dist/index.js`).
fn names_package(arg: &str, name: &str) -> bool {
    let spec = arg.rsplit_once('=').map_or(arg, |(_, v)| v);
    let spec = spec.rsplit_once("npm:").map_or(spec, |(_, v)| v);
    let named = spec
        .strip_prefix(name)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(['@', '/']));
    named || arg.contains(&format!("/{name}/")) || arg.ends_with(&format!("/{name}"))
}

fn absolute_dirs(agent_path: Option<&str>) -> Vec<PathBuf> {
    agent_path
        .map(|p| {
            std::env::split_paths(p)
                .filter(|d| d.is_absolute())
                .collect()
        })
        .unwrap_or_default()
}

fn find(dirs: &[PathBuf], name: &str) -> Option<PathBuf> {
    dirs.iter().map(|d| d.join(name)).find(|f| is_executable(f))
}

/// The raw `agents` entries, valid or not.
fn raw_entries(raw: &RawConfig) -> impl Iterator<Item = &Value> {
    raw.0
        .get("agents")
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(|a| a.values())
}

/// The `command` strings of the raw `agents` entries, valid or not.
fn raw_commands(raw: &RawConfig) -> impl Iterator<Item = &str> {
    raw_entries(raw).filter_map(|v| v.get("command")?.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{RESERVED_KEYS, check_agent, parse};
    use serde_json::json;
    use std::collections::BTreeSet;

    const TABLE: &[Builtin] = &[
        Builtin {
            key: "k",
            name: "K Agent",
            command: "cli-a",
            args: &["acp", "--x"],
            fallback: None,
            iii_cli_env: &[],
        },
        Builtin {
            key: "k2",
            name: "K2",
            command: "cli-b",
            args: &[],
            fallback: None,
            iii_cli_env: &[],
        },
    ];

    fn raw(value: Value) -> RawConfig {
        RawConfig::from_value(&value)
    }

    fn found(key: &'static str, path: &str, canonical: &str) -> Found {
        Found {
            key,
            path: PathBuf::from(path),
            canonical: Some(PathBuf::from(canonical)),
            stamp: None,
            fallback: false,
        }
    }

    /// The settings `value` gives once merged with `found`, `declared` and `old`.
    fn merged(
        value: Value,
        found: &[Found],
        declared: &[PathBuf],
        old: &Settings,
        keep: bool,
    ) -> Settings {
        let raw = raw(value);
        let mut settings = parse(&raw);
        merge(&mut settings, &raw, TABLE, found, declared, old, &|_| keep);
        settings
    }

    fn empty() -> Settings {
        parse(&raw(json!({})))
    }

    fn builtins(settings: &Settings) -> Vec<&str> {
        settings
            .agents
            .values()
            .filter(|e| e.builtin)
            .map(|e| e.key.as_str())
            .collect()
    }

    fn write_exe(path: &Path) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::write(path, "#!/bin/sh\nexit 0\n").unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn path_of(dirs: &[&Path]) -> String {
        std::env::join_paths(dirs).unwrap().into_string().unwrap()
    }

    #[test]
    fn every_row_is_a_valid_entry() {
        let mut keys = BTreeSet::new();
        let mut commands = BTreeSet::new();
        for row in BUILTINS {
            let entry = check_agent(
                row.key,
                &json!({"name": row.name, "command": row.command, "args": row.args}),
            )
            .unwrap_or_else(|i| panic!("{}: {i:?}", row.key));
            assert!(!entry.disabled, "{}", row.key);
            if let Some(f) = row.fallback {
                let args = fallback_args(&f, "/usr");
                check_agent(
                    row.key,
                    &json!({"name": row.name, "command": "npx", "args": args}),
                )
                .unwrap_or_else(|i| panic!("{}: {i:?}", row.key));
            }
            assert_eq!(entry.harness_id(), format!("acp-{}", row.key));
            assert!(!RESERVED_KEYS.contains(&row.key), "{}", row.key);
            assert!(keys.insert(row.key), "duplicate key {}", row.key);
            assert!(
                commands.insert(row.command),
                "duplicate command {}",
                row.command
            );
        }
    }

    #[test]
    fn the_table_is_the_designs() {
        assert_eq!(BUILTINS.len(), 31);
        let spot = [
            ("antigravity", "Antigravity", "agy", &["acp"][..]),
            ("claude", "Claude Code", "claude-agent-acp", &[][..]),
            ("codex", "Codex", "codex-acp", &[][..]),
            (
                "droid",
                "Factory Droid",
                "droid",
                &["exec", "--output-format", "acp-daemon"][..],
            ),
            ("glm-acp", "GLM ACP Agent", "glm-acp-agent", &[][..]),
            (
                "qwen",
                "Qwen Code",
                "qwen",
                &["--acp", "--experimental-skills"][..],
            ),
        ];
        for (key, name, command, args) in spot {
            let row = BUILTINS.iter().find(|r| r.key == key).unwrap();
            assert_eq!(
                *row,
                Builtin {
                    key,
                    name,
                    command,
                    args,
                    fallback: row.fallback,
                    iii_cli_env: row.iii_cli_env,
                }
            );
        }
        let with_fallback: Vec<_> = BUILTINS.iter().filter(|r| r.fallback.is_some()).collect();
        assert_eq!(with_fallback.len(), 2);
        assert_eq!(with_fallback[0].key, "claude");
        assert_eq!(
            with_fallback[0].fallback,
            Some(Fallback {
                needs: "claude",
                package: "@agentclientprotocol/claude-agent-acp@0.114.0",
                earlier: &["@zed-industries/claude-code-acp", "claude-code-acp"],
                env: "CLAUDE_CODE_EXECUTABLE",
                missing: CLAUDE_ACP_MISSING,
            })
        );
        assert_eq!(with_fallback[1].key, "codex");
        assert_eq!(
            with_fallback[1].fallback,
            Some(Fallback {
                needs: "codex",
                package: "@agentclientprotocol/codex-acp@2.13.0",
                earlier: &["@zed-industries/codex-acp"],
                env: "CODEX_PATH",
                missing: CODEX_ACP_MISSING,
            })
        );
        assert!(CODEX_ACP_MISSING.chars().count() <= 300);
        let with_env: Vec<_> = BUILTINS
            .iter()
            .filter(|r| !r.iii_cli_env.is_empty())
            .collect();
        assert_eq!(with_env.len(), 1);
        assert_eq!(with_env[0].iii_cli_env, CODEX_III_CLI_ENV);
        assert!(CODEX_III_CLI_ENV[0].1.contains(r#""III_URL":"{III_URL}""#));
        assert_eq!(with_env[0].key, "codex");
        assert_eq!(BUILTINS[0].key, "antigravity");
        assert_eq!(BUILTINS[30].key, "vibe");
    }

    #[test]
    fn the_readme_lists_every_row_and_nothing_else() {
        let readme = include_str!("../README.md");
        let section = readme
            .split("\n## Built-in agents\n")
            .nth(1)
            .expect("a Built-in agents section");
        let lines = section
            .lines()
            .skip_while(|l| *l != "| Key | Name | Command | Source |")
            .skip(2);
        let rows: Vec<&str> = lines.take_while(|l| l.starts_with('|')).collect();
        let want: Vec<String> = BUILTINS
            .iter()
            .map(|r| {
                let command = std::iter::once(r.command)
                    .chain(r.args.iter().copied())
                    .collect::<Vec<_>>()
                    .join(" ");
                let mut command = format!("`{command}`");
                if let Some(f) = r.fallback {
                    let args = fallback_args(&f, "<prefix>").join(" ");
                    command += &format!(
                        ", else `{NPX} {args}` when `{}` and `{NPX}` are found",
                        f.needs
                    );
                }
                let source = if ["antigravity", "opencode", "claude"].contains(&r.key) {
                    "Verified live"
                } else {
                    "ACP registry"
                };
                format!("| `{}` | {} | {command} | {source} |", r.key, r.name)
            })
            .collect();
        assert_eq!(rows, want);
    }

    #[test]
    fn detect_finds_an_executable_in_an_absolute_folder_only() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        write_exe(&d.join("cli-a"));
        std::fs::write(d.join("cli-b"), "not executable").unwrap();
        std::fs::create_dir(d.join("cli-c")).unwrap();
        std::os::unix::fs::symlink(d.join("cli-a"), d.join("cli-e")).unwrap();
        let rows = |commands: &[&'static str]| -> Vec<Builtin> {
            commands
                .iter()
                .map(|c| Builtin {
                    key: c,
                    name: c,
                    command: c,
                    args: &[],
                    fallback: None,
                    iii_cli_env: &[],
                })
                .collect()
        };
        let table = rows(&["cli-a", "cli-b", "cli-c", "cli-d"]);
        let agent_path = path_of(&[d]);

        let hits = detect(&table, Some(&agent_path));
        assert_eq!(hits.len(), 1, "{hits:?}");
        let a = &hits[0];
        assert_eq!(a.key, "cli-a");
        assert_eq!(a.path, d.join("cli-a"));
        let canonical_a = std::fs::canonicalize(d.join("cli-a")).unwrap();
        assert_eq!(a.canonical.as_ref(), Some(&canonical_a));
        let len = std::fs::metadata(d.join("cli-a")).unwrap().len();
        assert_eq!(a.stamp.map(|(l, _)| l), Some(len));

        let e = detect(&rows(&["cli-e"]), Some(&agent_path));
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].path, d.join("cli-e"));
        assert_eq!(e[0].canonical.as_ref(), Some(&canonical_a));
        assert_eq!(e[0].stamp.map(|(l, _)| l), Some(len));

        // The same folder as a relative entry is not searched.
        let cwd = std::env::current_dir().unwrap();
        let relative = pathdiff(d, &cwd);
        assert!(relative.is_relative());
        let relative = format!("{}:", relative.display());
        assert_eq!(detect(&table, Some(&relative)), vec![]);
        assert_eq!(detect(&table, None), vec![]);
    }

    /// `to` written relative to `from` (both absolute), with `..` steps.
    fn pathdiff(to: &Path, from: &Path) -> PathBuf {
        let to: Vec<_> = to.components().collect();
        let from: Vec<_> = from.components().collect();
        let common = to.iter().zip(&from).take_while(|(a, b)| a == b).count();
        let mut out = PathBuf::new();
        for _ in common..from.len() {
            out.push("..");
        }
        for c in &to[common..] {
            out.push(c);
        }
        out
    }

    #[test]
    fn declared_files_resolves_names_and_absolute_paths() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        write_exe(&d.join("cli-a"));
        let links = tempfile::tempdir().unwrap();
        let link = links.path().join("link");
        std::os::unix::fs::symlink(d.join("cli-a"), &link).unwrap();
        let agent_path = format!("rel:{}", path_of(&[d]));
        let value = json!({"agents": {
            "a": {"command": "cli-a"},
            "b": {"command": link.to_str().unwrap()},
            "c": {"command": "./cli-a"},
            "d": {"command": "missing"},
            "e": {"args": 5},
            "f": "cli-a"
        }});
        let canonical = std::fs::canonicalize(d.join("cli-a")).unwrap();
        assert_eq!(
            declared_files(&raw(value), Some(&agent_path)),
            vec![canonical.clone(), canonical]
        );
        assert_eq!(
            declared_files(&raw(json!({"agents": ["x"]})), Some(&agent_path)),
            Vec::<PathBuf>::new()
        );
    }

    #[test]
    fn merge_adds_a_found_row_as_a_builtin_entry() {
        let f = found("k", "/opt/bin/cli-a", "/real/cli-a");
        let s = merged(json!({}), &[f], &[], &empty(), true);
        assert_eq!(s.agents.len(), 1);
        assert_eq!(
            s.agents["k"],
            AgentEntry {
                key: "k".into(),
                name: "K Agent".into(),
                command: "/opt/bin/cli-a".into(),
                args: vec!["acp".into(), "--x".into()],
                env: Default::default(),
                mode: None,
                cwd: None,
                disabled: false,
                builtin: true,
            }
        );
        // A declared entry under another key stays as the person wrote it.
        let s = merged(
            json!({"agents": {"mine": {"command": "other"}}}),
            &[found("k", "/opt/bin/cli-a", "/real/cli-a")],
            &[],
            &empty(),
            true,
        );
        assert_eq!(builtins(&s), vec!["k"]);
        assert!(!s.agents["mine"].builtin);
    }

    #[test]
    fn auto_detect_off_adds_nothing() {
        let f = found("k", "/opt/bin/cli-a", "/real/cli-a");
        let s = merged(json!({"auto_detect": false}), &[f], &[], &empty(), true);
        assert!(s.agents.is_empty());
    }

    #[test]
    fn an_entry_with_the_same_key_wins() {
        for entry in [
            json!({"command": "x"}),
            json!({"disabled": true}),
            json!({"args": 5}),
        ] {
            let f = found("k", "/opt/bin/cli-a", "/real/cli-a");
            let s = merged(json!({"agents": {"k": entry}}), &[f], &[], &empty(), true);
            assert_eq!(builtins(&s), Vec::<&str>::new(), "{entry}");
        }
    }

    #[test]
    fn an_entry_with_the_same_command_wins() {
        let f = found("k", "/opt/bin/cli-a", "/real/cli-a");
        for command in [
            TABLE[0].command,
            "/opt/bin/cli-a",
            "/real/cli-a",
            "/other/folder/cli-a",
        ] {
            for mine in [
                json!({"command": command}),
                json!({"command": command, "disabled": true}),
                json!({"command": command, "args": 5}),
            ] {
                let s = merged(
                    json!({"agents": {"mine": mine}}),
                    std::slice::from_ref(&f),
                    &[],
                    &empty(),
                    true,
                );
                assert_eq!(builtins(&s), Vec::<&str>::new(), "{mine}");
            }
        }
    }

    #[test]
    fn another_name_or_symlink_for_the_same_file_wins() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        write_exe(&d.join("real"));
        write_exe(&d.join("other"));
        std::os::unix::fs::symlink(d.join("real"), d.join("cli-a")).unwrap();
        std::os::unix::fs::symlink(d.join("real"), d.join("alias")).unwrap();
        let second = tempfile::tempdir().unwrap();
        let cli_a2 = second.path().join("cli-a2");
        std::os::unix::fs::symlink(d.join("real"), &cli_a2).unwrap();
        let agent_path = path_of(&[d]);
        let hits = detect(&TABLE[..1], Some(&agent_path));
        assert_eq!(hits.len(), 1);

        for command in ["alias", cli_a2.to_str().unwrap()] {
            let value = json!({"agents": {"mine": {"command": command}}});
            let declared = declared_files(&raw(value.clone()), Some(&agent_path));
            assert_eq!(declared.len(), 1, "{command}");
            let s = merged(value, &hits, &declared, &empty(), true);
            assert_eq!(builtins(&s), Vec::<&str>::new(), "{command}");
        }
        let value = json!({"agents": {"mine": {"command": "other"}}});
        let declared = declared_files(&raw(value.clone()), Some(&agent_path));
        assert_eq!(declared.len(), 1);
        let s = merged(value, &hits, &declared, &empty(), true);
        assert_eq!(builtins(&s), vec!["k"]);
    }

    #[test]
    fn two_rows_on_one_file_keep_the_first() {
        let hits = [
            found("k", "/opt/bin/cli-a", "/real/file"),
            found("k2", "/opt/bin/cli-b", "/real/file"),
        ];
        let s = merged(json!({}), &hits, &[], &empty(), true);
        assert_eq!(builtins(&s), vec!["k"]);
        // With no canonical path the two are not known to be one file.
        let hits = hits.map(|f| Found {
            canonical: None,
            ..f
        });
        let s = merged(json!({}), &hits, &[], &empty(), true);
        assert_eq!(builtins(&s), vec!["k", "k2"]);
    }

    #[test]
    fn a_builtin_not_found_is_kept_only_when_keep_says_so() {
        let old = merged(
            json!({}),
            &[found("k", "/opt/bin/cli-a", "/real/cli-a")],
            &[],
            &empty(),
            true,
        );
        assert_eq!(builtins(&old), vec!["k"]);

        let s = merged(json!({}), &[], &[], &old, true);
        assert_eq!(s.agents.get("k"), old.agents.get("k"));
        let s = merged(json!({}), &[], &[], &old, false);
        assert!(s.agents.is_empty());

        for value in [
            json!({"agents": {"k": {"disabled": true}}}),
            json!({"agents": {"mine": {"command": "/elsewhere/cli-a"}}}),
            json!({"agents": {"mine": {"command": "cli-a", "args": 5}}}),
            json!({"auto_detect": false}),
        ] {
            let s = merged(value.clone(), &[], &[], &old, true);
            assert_eq!(builtins(&s), Vec::<&str>::new(), "{value}");
        }
        // A declared entry is never kept from `old`.
        let declared = parse(&raw(json!({"agents": {"k2": {"command": "x"}}})));
        let s = merged(json!({}), &[], &[], &declared, true);
        assert!(s.agents.is_empty());
    }

    #[test]
    fn a_found_row_skipped_for_the_persons_entry_is_not_kept_from_old() {
        // The found file's name differs from the row's command: only the
        // canonical path or the declared file tell it is the same CLI.
        let f = found("k", "/opt/bin/cli-a", "/real/other-name");
        let old = merged(json!({}), std::slice::from_ref(&f), &[], &empty(), true);
        assert_eq!(builtins(&old), vec!["k"]);

        let mine = json!({"agents": {"mine": {"command": "/real/other-name"}}});
        let s = merged(mine, std::slice::from_ref(&f), &[], &old, true);
        assert_eq!(builtins(&s), Vec::<&str>::new());

        let alias = json!({"agents": {"mine": {"command": "alias"}}});
        let declared = [PathBuf::from("/real/other-name")];
        let s = merged(alias, std::slice::from_ref(&f), &declared, &old, true);
        assert_eq!(builtins(&s), Vec::<&str>::new());
    }

    /// `claude`, `npx` and `claude-agent-acp`, those of `names` only, as
    /// executables in a new folder.
    fn installed(names: &[&str]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for name in names {
            write_exe(&dir.path().join(name));
        }
        dir
    }

    /// The real table's built-ins for the files in `dir`, merged with `value`.
    fn claude_for(dir: &Path, value: Value) -> Settings {
        let agent_path = path_of(&[dir]);
        let hits = detect(BUILTINS, Some(&agent_path));
        let raw = raw(value);
        let declared = declared_files(&raw, Some(&agent_path));
        let mut settings = parse(&raw);
        merge(
            &mut settings,
            &raw,
            BUILTINS,
            &hits,
            &declared,
            &empty(),
            &|_| true,
        );
        settings
    }

    #[test]
    fn claude_and_npx_make_claude_code_run_through_npx() {
        let dir = installed(&["claude", "npx"]);
        let d = dir.path();
        // `claude` and `npx` of different lengths: the stamp is `claude`'s.
        std::fs::write(d.join("claude"), "#!/bin/sh\n# the claude CLI\nexit 0\n").unwrap();
        let agent_path = path_of(&[d]);
        let hits = detect(BUILTINS, Some(&agent_path));
        assert_eq!(hits.len(), 1, "{hits:?}");
        let hit = &hits[0];
        assert_eq!(hit.key, "claude");
        assert!(hit.fallback);
        assert_eq!(hit.path, d.join("npx"));
        let claude = d.join("claude");
        assert_eq!(hit.canonical, std::fs::canonicalize(&claude).ok());
        let len = std::fs::metadata(&claude).unwrap().len();
        assert_ne!(len, std::fs::metadata(d.join("npx")).unwrap().len());
        assert_eq!(hit.stamp.map(|(l, _)| l), Some(len));

        let s = claude_for(d, json!({}));
        assert_eq!(builtins(&s), vec!["claude"]);
        assert_eq!(
            s.agents["claude"],
            AgentEntry {
                key: "claude".into(),
                name: "Claude Code".into(),
                command: d.join("npx").to_str().unwrap().into(),
                args: vec![
                    format!("--prefix={}", d.parent().unwrap().display()),
                    "-y".into(),
                    "@agentclientprotocol/claude-agent-acp@0.114.0".into()
                ],
                env: Default::default(),
                mode: None,
                cwd: None,
                disabled: false,
                builtin: true,
            }
        );
    }

    #[test]
    fn the_adapter_found_wins_over_npx() {
        let dir = installed(&["claude", "npx", "claude-agent-acp"]);
        let d = dir.path();
        let hits = detect(BUILTINS, Some(&path_of(&[d])));
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert!(!hits[0].fallback);
        let s = claude_for(d, json!({}));
        let entry = &s.agents["claude"];
        assert_eq!(Path::new(&entry.command), d.join("claude-agent-acp"));
        assert!(entry.args.is_empty());
    }

    #[test]
    fn npx_alone_is_no_agent() {
        for names in [&["npx"][..], &[][..]] {
            let dir = installed(names);
            let hits = detect(BUILTINS, Some(&path_of(&[dir.path()])));
            assert_eq!(hits, vec![], "{names:?}");
        }
        // The two in different folders of the agent PATH count.
        let (a, b) = (installed(&["claude"]), installed(&["npx"]));
        let hits = detect(BUILTINS, Some(&path_of(&[a.path(), b.path()])));
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].path, b.path().join("npx"));
    }

    #[test]
    fn claude_alone_makes_claude_code_that_runs_nothing_and_says_how_to_install() {
        let dir = installed(&["claude"]);
        let d = dir.path();
        let hits = detect(BUILTINS, Some(&path_of(&[d])));
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert!(hits[0].fallback);
        assert!(hits[0].runs_nothing());
        assert_eq!(
            hits[0].canonical,
            std::fs::canonicalize(d.join("claude")).ok()
        );

        let s = claude_for(d, json!({}));
        assert_eq!(builtins(&s), vec!["claude"]);
        let entry = &s.agents["claude"];
        assert_eq!(entry.command, "claude-agent-acp");
        assert!(entry.args.is_empty());
        assert!(fallback_of(BUILTINS, entry).is_none());
        let detail = missing_adapter(BUILTINS, entry).unwrap();
        assert_eq!(
            detail,
            "Claude Code needs its ACP adapter. Download the `claude-agent-acp` archive for this computer from \
             https://github.com/agentclientprotocol/claude-agent-acp/releases, unpack it into its own folder, and put a symlink to \
             its `claude-agent-acp` in a folder on the PATH."
        );
        assert!(detail.chars().count() <= 300);
        // The other forms run something.
        for names in [&["claude", "npx"][..], &["claude-agent-acp"][..]] {
            let other = installed(names);
            let s = claude_for(other.path(), json!({}));
            assert_eq!(
                missing_adapter(BUILTINS, &s.agents["claude"]),
                None,
                "{names:?}"
            );
        }
    }

    #[test]
    fn an_entry_that_runs_the_adapter_hides_claude_code_in_either_form() {
        let npx = installed(&["claude", "npx"]);
        let adapter = installed(&["claude", "npx", "claude-agent-acp"]);
        let alone = installed(&["claude"]);
        let package = "@agentclientprotocol/claude-agent-acp";
        for mine in [
            json!({"command": "npx", "args": ["-y", package]}),
            json!({"command": "npx", "args": ["-y", format!("{package}@0.113.0")]}),
            json!({"command": "bunx", "args": [package], "disabled": true}),
            json!({"command": "npx", "args": [package], "env": 5}),
            json!({"command": "claude-agent-acp"}),
            json!({"command": "/opt/elsewhere/claude-agent-acp", "disabled": true}),
            // The package after an `=`, as an alias, or as a folder in a path.
            json!({"command": "npx", "args": [format!("--package={package}"), "claude-agent-acp"]}),
            json!({"command": "npm", "args": ["exec", format!("--package={package}@0.114.0"), "--", "claude-agent-acp"]}),
            json!({"command": "npx", "args": ["-p", format!("cc@npm:{package}"), "cc"]}),
            json!({"command": "node", "args": [format!("/usr/lib/node_modules/{package}/dist/index.js")]}),
            // The adapter's earlier package and executable names.
            json!({"command": "npx", "args": ["-y", "@zed-industries/claude-code-acp"]}),
            json!({"command": "claude-code-acp"}),
            json!({"command": "/home/u/bin/claude-code-acp", "disabled": true}),
            // A wrapper script that points the adapter at a Claude CLI.
            json!({"command": "/home/u/bin/claude-acp.sh", "env": {"CLAUDE_CODE_EXECUTABLE": "/usr/bin/claude"}}),
        ] {
            for dir in [&npx, &adapter, &alone] {
                let s = claude_for(dir.path(), json!({"agents": {"mine": mine}}));
                assert_eq!(builtins(&s), Vec::<&str>::new(), "{mine}");
            }
        }
        // `npx` running something else, or a package that only starts the
        // same, hides nothing.
        let found_npx = npx.path().join("npx");
        for mine in [
            json!({"command": "npx", "args": ["-y", "some-other-agent"]}),
            json!({"command": "npx", "args": ["-y", format!("{package}-extra")]}),
            json!({"command": "npx", "args": [format!("--package={package}-extra")]}),
            json!({"command": "claude"}),
            // The exact `npx` the built-in runs, running something else.
            json!({"command": found_npx.to_str().unwrap(), "args": ["cowsay"]}),
        ] {
            let s = claude_for(npx.path(), json!({"agents": {"mine": mine}}));
            assert_eq!(builtins(&s), vec!["claude"], "{mine}");
        }
    }

    #[test]
    fn claude_code_through_npx_or_without_its_adapter_turns_off_as_every_builtin() {
        for names in [&["claude", "npx"][..], &["claude"][..]] {
            let dir = installed(names);
            for value in [
                json!({"agents": {"claude": {"disabled": true}}}),
                json!({"agents": {"claude": {"command": "/opt/bin/mine"}}}),
                json!({"auto_detect": false}),
            ] {
                let s = claude_for(dir.path(), value.clone());
                assert_eq!(builtins(&s), Vec::<&str>::new(), "{names:?} {value}");
            }
        }
    }

    #[test]
    fn a_live_claude_code_stays_while_npx_and_the_adapter_are_missing() {
        for names in [&["claude", "npx"][..], &["claude", "claude-agent-acp"][..]] {
            let dir = installed(names);
            let old = claude_for(dir.path(), json!({}));
            for name in names.iter().skip(1) {
                std::fs::remove_file(dir.path().join(name)).unwrap();
            }
            let hits = detect(BUILTINS, Some(&path_of(&[dir.path()])));
            assert!(hits[0].runs_nothing(), "{names:?}");
            let merged_with = |live: bool| {
                let raw = raw(json!({}));
                let mut s = parse(&raw);
                merge(&mut s, &raw, BUILTINS, &hits, &[], &old, &|_| live);
                s.agents["claude"].clone()
            };
            assert_eq!(merged_with(true), old.agents["claude"], "{names:?}");
            assert_eq!(merged_with(false).command, "claude-agent-acp", "{names:?}");
        }
    }

    #[test]
    fn claude_code_without_its_adapter_moves_to_npx_or_to_the_adapter_once_found() {
        for live in [false, true] {
            for names in [&["npx"][..], &["npx", "claude-agent-acp"][..]] {
                let dir = installed(&["claude"]);
                let old = claude_for(dir.path(), json!({}));
                for name in names {
                    write_exe(&dir.path().join(name));
                }
                let hits = detect(BUILTINS, Some(&path_of(&[dir.path()])));
                let raw = raw(json!({}));
                let mut s = parse(&raw);
                merge(&mut s, &raw, BUILTINS, &hits, &[], &old, &|_| live);
                let entry = &s.agents["claude"];
                let case = format!("{names:?} live {live}");
                if names.len() == 2 {
                    let adapter = dir.path().join("claude-agent-acp");
                    assert_eq!(Path::new(&entry.command), adapter, "{case}");
                    assert!(entry.args.is_empty(), "{case}");
                } else if live {
                    assert_eq!(entry, &old.agents["claude"], "{case}");
                } else {
                    assert_eq!(Path::new(&entry.command), dir.path().join("npx"), "{case}");
                    assert_eq!(fallback_of(BUILTINS, entry).unwrap().package, CLAUDE_ACP);
                }
            }
        }
    }

    #[test]
    fn claude_code_through_npx_kept_from_old_follows_the_same_rules() {
        let dir = installed(&["claude", "npx"]);
        let old = claude_for(dir.path(), json!({}));
        let kept = |value: Value| {
            let raw = raw(value);
            let mut s = parse(&raw);
            merge(&mut s, &raw, BUILTINS, &[], &[], &old, &|_| true);
            builtins(&s)
                .into_iter()
                .map(String::from)
                .collect::<Vec<_>>()
        };
        assert_eq!(kept(json!({})), vec!["claude"]);
        // Another `npx` entry does not hide it; the adapter's package does.
        let other = json!({"agents": {"mine": {"command": "npx", "args": ["cowsay"]}}});
        assert_eq!(kept(other), vec!["claude"]);
        let found_npx = dir.path().join("npx");
        let exact = json!({"agents": {"mine": {"command": found_npx.to_str().unwrap(), "args": ["cowsay"]}}});
        assert_eq!(kept(exact), vec!["claude"]);
        let package = json!({"agents": {"mine": {"command": "npx", "args": [CLAUDE_ACP]}}});
        assert_eq!(kept(package), Vec::<String>::new());
        let earlier = json!({"agents": {"mine": {"command": "/opt/bin/claude-code-acp"}}});
        assert_eq!(kept(earlier), Vec::<String>::new());
    }

    #[test]
    fn a_declared_file_inside_the_adapters_package_hides_claude_code() {
        let npx = installed(&["claude", "npx"]);
        let package = npx
            .path()
            .join("lib/node_modules/@agentclientprotocol/claude-agent-acp/dist");
        std::fs::create_dir_all(&package).unwrap();
        write_exe(&package.join("index.js"));
        let links = tempfile::tempdir().unwrap();
        let link = links.path().join("cc-acp");
        std::os::unix::fs::symlink(package.join("index.js"), &link).unwrap();
        let s = claude_for(
            npx.path(),
            json!({"agents": {"mine": {"command": link.to_str().unwrap()}}}),
        );
        assert_eq!(builtins(&s), Vec::<&str>::new());
    }

    #[test]
    fn codex_follows_the_same_fallback_rules_as_claude_code() {
        let npx = installed(&["codex", "npx"]);
        let d = npx.path();
        let s = claude_for(d, json!({}));
        assert_eq!(builtins(&s), vec!["codex"]);
        let entry = &s.agents["codex"];
        assert_eq!(Path::new(&entry.command), d.join("npx"));
        let prefix = format!("--prefix={}", d.parent().unwrap().display());
        assert_eq!(entry.args, [prefix.as_str(), "-y", CODEX_ACP]);
        assert_eq!(iii_cli_env(BUILTINS, entry), CODEX_III_CLI_ENV);
        // The adapter found wins over `npx`; `codex` alone runs nothing.
        let adapter = installed(&["codex", "npx", "codex-acp"]);
        let entry = &claude_for(adapter.path(), json!({})).agents["codex"];
        assert_eq!(Path::new(&entry.command), adapter.path().join("codex-acp"));
        assert_eq!(iii_cli_env(BUILTINS, entry), CODEX_III_CLI_ENV);
        let alone = installed(&["codex"]);
        let entry = &claude_for(alone.path(), json!({})).agents["codex"];
        assert_eq!(missing_adapter(BUILTINS, entry), Some(CODEX_ACP_MISSING));
        // An entry that runs the adapter hides it, `CODEX_PATH` as `CLAUDE_CODE_EXECUTABLE` does.
        for mine in [
            json!({"command": "npx", "args": ["-y", "@agentclientprotocol/codex-acp"]}),
            json!({"command": "npx", "args": ["-y", "@zed-industries/codex-acp"]}),
            json!({"command": "/opt/bin/codex-acp", "disabled": true}),
            json!({"command": "/home/u/bin/codex.sh", "env": {"CODEX_PATH": "/usr/bin/codex"}}),
        ] {
            let s = claude_for(d, json!({"agents": {"mine": mine}}));
            assert_eq!(builtins(&s), Vec::<&str>::new(), "{mine}");
        }
        // An own `codex` entry is not the built-in: it gets no `CODEX_CONFIG`.
        let own = claude_for(d, json!({"agents": {"codex": {"command": "codex-acp"}}}));
        assert!(iii_cli_env(BUILTINS, &own.agents["codex"]).is_empty());
    }

    #[test]
    fn the_fallback_runs_npx_with_its_install_folder_as_the_project() {
        assert_eq!(npx_prefix(Path::new("/usr/bin/npx")), Path::new("/usr"));
        assert_eq!(
            npx_prefix(Path::new("/opt/node/bin/npx")),
            Path::new("/opt/node")
        );
        assert_eq!(npx_prefix(Path::new("/npx")), Path::new("/"));
        let f = BUILTINS.iter().find_map(|r| r.fallback).unwrap();
        assert_eq!(
            fallback_args(&f, "/usr"),
            [
                "--prefix=/usr",
                "-y",
                "@agentclientprotocol/claude-agent-acp@0.114.0"
            ]
        );
    }

    #[test]
    fn a_live_claude_code_stays_on_the_adapter_while_only_npx_is_found() {
        let adapter = installed(&["claude", "npx", "claude-agent-acp"]);
        let old = claude_for(adapter.path(), json!({}));
        assert!(fallback_of(BUILTINS, &old.agents["claude"]).is_none());
        std::fs::remove_file(adapter.path().join("claude-agent-acp")).unwrap();
        let agent_path = path_of(&[adapter.path()]);
        let hits = detect(BUILTINS, Some(&agent_path));
        assert!(hits[0].fallback);
        let merged_with = |live: bool| {
            let raw = raw(json!({}));
            let mut s = parse(&raw);
            merge(&mut s, &raw, BUILTINS, &hits, &[], &old, &|_| live);
            s.agents["claude"].clone()
        };
        assert_eq!(merged_with(true), old.agents["claude"]);
        let moved = merged_with(false);
        assert_eq!(moved.command, adapter.path().join("npx").to_str().unwrap());
        assert!(fallback_of(BUILTINS, &moved).is_some());
    }

    #[test]
    fn a_found_path_that_is_not_utf8_is_skipped() {
        use std::os::unix::ffi::OsStrExt;
        let path = PathBuf::from(OsStr::from_bytes(b"/opt/\xffbin/cli-a"));
        let f = Found {
            path,
            ..found("k", "", "/real/cli-a")
        };
        let s = merged(json!({}), &[f], &[], &empty(), true);
        assert!(s.agents.is_empty());
    }
}
