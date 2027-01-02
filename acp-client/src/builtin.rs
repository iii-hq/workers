//! The agent CLIs the worker knows, and the entries it makes for the ones
//! installed on the agent PATH. A person's own entry always wins: a built-in
//! is skipped when an entry has its key or runs the same command, file or
//! package.

use crate::config::{AgentEntry, Issue, RawConfig, Settings};
use crate::process::is_executable;
use crate::route::Direct;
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
    /// The ACP version the worker offers it first: 2 or 1.
    pub protocol: u8,
    /// The agent finds a session by its id alone, whatever folder it is
    /// resumed in and however the agent is started: a chat that moves to
    /// another folder keeps its session, as seen live, and so does one whose
    /// agent starts with another command, such as a new adapter version.
    pub moves_sessions: bool,
    /// The account family its turns run on (harness-hub W8): the worker
    /// that holds the family names each account's folder, and the agent
    /// starts with it ([`account_home`]).
    pub account_family: Option<&'static str>,
    /// A bridge to the agent's own program, when its setting is on.
    pub app_server: Option<Direct>,
    /// Set for the agent whatever else is on, as its registry entry says.
    pub env: &'static [(&'static str, &'static str)],
    /// Other programs have the command's name too (`fx` is also a JSON
    /// viewer): the row shows only once the program answered as an ACP agent.
    pub shared_name: bool,
    /// The modes in which it asks before a command that can reach the
    /// engine: they hold a conversation with limits, which runs in the first
    /// unless the person picked another of them (`limits.rs`). Empty: the
    /// agent alone decides what it asks about.
    pub asks_in: &'static [&'static str],
    /// Whether it asks before it acts, in a chat on Manual or Auto.
    pub asks: Asks,
}

/// What the real program of an agent showed about asking before it acts, in a
/// chat on Manual or Auto. This is the one place that says it: which agents
/// come by themselves, the line in a chat, the README's table and the tests
/// go by it. A scripted agent in a test shows nothing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Asks {
    /// It was seen to ask before a command.
    Seen,
    /// It was seen to act on some things without asking.
    Partly,
    /// Nobody has looked yet.
    Unchecked,
    /// Nobody has looked yet, so it stays off until the person turns it on.
    Off,
}

impl Asks {
    /// The line a chat that should ask gets once.
    pub(crate) fn notice(self, name: &str) -> Option<String> {
        match self {
            Asks::Seen => None,
            Asks::Partly => Some(format!(
                "{name} asks before only some of what it does, on Manual and Auto too."
            )),
            Asks::Unchecked | Asks::Off => Some(format!(
                "{name} hasn't been checked for asking first: it may act without a card, on Manual and Auto too."
            )),
        }
    }
}

/// The table's word on the agent that `entry` runs: the row it was made from,
/// or the one whose command it names. `None` for a program the table doesn't
/// know, which the person set up themselves.
pub(crate) fn asks(table: &[Builtin], entry: &AgentEntry) -> Option<Asks> {
    let same = |row: &&Builtin| match entry.builtin {
        true => row.key == entry.key,
        false => runs_by_name(&entry.command, row),
    };
    table.iter().find(same).map(|row| row.asks)
}

/// Tells of each built-in the person turned on that is not there, and why.
pub(crate) fn tell_missing(settings: &mut Settings, raw: &RawConfig) {
    let raw_agents = raw.0.get("agents").and_then(Value::as_object);
    for (key, _) in raw_agents
        .into_iter()
        .flatten()
        .filter(|(k, v)| turns_on(k, v))
    {
        if settings.agents.contains_key(key) {
            continue;
        }
        let command = BUILTINS.iter().find(|row| row.key == key.as_str());
        let command = command.map_or("", |row| row.command);
        let why = match settings.auto_detect {
            false => "`auto_detect` is off".to_string(),
            true => {
                format!("`{command}` isn't on the agent PATH, or another agent of yours runs it")
            }
        };
        settings.issues.push(Issue {
            path: format!("agents.{key}"),
            message: format!("The agent `{key}` is turned on but isn't there: {why}."),
        });
    }
}

/// Whether a raw entry says only that a built-in is on: `{"disabled": false}`.
pub(crate) fn turns_on(key: &str, value: &Value) -> bool {
    let Some(entry) = value.as_object() else {
        return false;
    };
    entry.get("disabled") == Some(&Value::Bool(false))
        && entry
            .iter()
            .all(|(field, value)| field == "disabled" || value.is_null())
        && BUILTINS.iter().any(|row| row.key == key)
}

/// The variable that names an account's folder, by family.
pub fn account_home(family: &str) -> Option<&'static str> {
    match family {
        CODEX_FAMILY => Some("CODEX_HOME"),
        _ => None,
    }
}

/// Codex's account family (harness-hub D101).
pub const CODEX_FAMILY: &str = "codex";

/// The id provider-openai-codex gives Codex's own folder (`~/.codex`), the
/// account a Codex agent runs on when it is given no other (D479).
pub const CODEX_BUILTIN_ACCOUNT: &str = "default";

/// The built-in account of `family`: the agent's own sign-in.
pub fn builtin_account(family: &str) -> Option<&'static str> {
    (family == CODEX_FAMILY).then_some(CODEX_BUILTIN_ACCOUNT)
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
    /// The adapter runs `needs` itself, looked up by name: the entry names the
    /// file found in `env`.
    pub runs_needs: bool,
}

/// The Codex ACP adapter, pinned to its latest version. Live runs were with
/// 2.13.0, not with this one yet.
pub const CODEX_ACP: &str = "@agentclientprotocol/codex-acp@2.18.0";

/// The detail of Codex found with `codex` alone.
pub const CODEX_ACP_MISSING: &str = "Codex needs its ACP adapter. Install it with `npm install -g @agentclientprotocol/codex-acp`, \
     which puts `codex-acp` on the PATH, or install Node.js so that `npx` can run it.";

/// pi's ACP adapter, pinned to the version run live.
pub const PI_ACP: &str = "pi-acp@0.0.36";

/// The detail of pi found with `pi` alone.
pub const PI_ACP_MISSING: &str = "pi needs its ACP adapter. Install it with `npm install -g pi-acp`, \
     which puts `pi-acp` on the PATH, or install Node.js so that `npx` can run it.";

/// A `shell_environment_policy` that does not inherit everything
/// (`inherit = "core"`) drops `III_URL` from Codex's shell, so `iii` would
/// address the default engine. `"{III_URL}"` is replaced with the engine
/// address (`process::child_env`). Network is not set here: the adapter sends
/// its mode's sandbox, network off, with each turn, so Codex asks to run `iii`
/// outside the sandbox.
pub const CODEX_III_CLI_ENV: &[(&str, &str)] = &[(
    "CODEX_CONFIG",
    r#"{"shell_environment_policy":{"set":{"III_URL":"{III_URL}"}}}"#,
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

/// The account family of `entry`'s row in `table`, when `entry` is that
/// built-in: a person's own entry runs on what its `env` says.
pub fn account_family(table: &[Builtin], entry: &AgentEntry) -> Option<&'static str> {
    let row = table.iter().find(|r| entry.builtin && r.key == entry.key);
    row.and_then(|r| r.account_family)
}

/// The modes that hold `entry` to a conversation's limits, when it is the
/// built-in of a row in `table` that has some.
pub fn asks_in(table: &[Builtin], entry: &AgentEntry) -> &'static [&'static str] {
    let row = table.iter().find(|r| entry.builtin && r.key == entry.key);
    row.map_or(&[], |r| r.asks_in)
}

/// Whether `entry` is a person's own entry in place of a built-in that runs
/// on an account family: its conversations may still say the built-in's
/// account is in use.
pub fn replaces_family(table: &[Builtin], entry: &AgentEntry) -> bool {
    let row = table.iter().find(|r| !entry.builtin && r.key == entry.key);
    row.is_some_and(|r| r.account_family.is_some())
}

/// Whether `entry` is the built-in of a row in `table` whose command's name
/// other programs have too.
pub fn shares_name(table: &[Builtin], entry: &AgentEntry) -> bool {
    let row = table.iter().find(|r| entry.builtin && r.key == entry.key);
    row.is_some_and(|r| r.shared_name)
}

/// Whether `entry` is the built-in of a row in `table` that finds its
/// sessions by their id alone.
pub fn moves_sessions(table: &[Builtin], entry: &AgentEntry) -> bool {
    let row = table.iter().find(|r| entry.builtin && r.key == entry.key);
    row.is_some_and(|r| r.moves_sessions)
}

/// The bridge for a built-in, or an entry that runs exactly OpenCode's
/// own ACP command. Both OpenCode transports use the same executable.
pub fn app_server(table: &[Builtin], entry: &AgentEntry) -> Option<Direct> {
    let row = table.iter().find(|r| entry.builtin && r.key == entry.key);
    row.and_then(|r| r.app_server).or_else(|| {
        crate::habits::Habits::opencode_acp(entry).then_some(Direct::OpenCode("opencode"))
    })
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
/// live, the others from the ACP registry, and fx from its own site.
pub const BUILTINS: &[Builtin] = &[
    row("antigravity", "Antigravity", "agy", &["acp"]),
    looked(Asks::Partly, row("omp", "omp", "omp", &["acp"])),
    Builtin {
        app_server: Some(Direct::OpenCode("opencode")),
        asks: Asks::Seen,
        ..row("opencode", "OpenCode", "opencode", &["acp"])
    },
    looked(Asks::Off, row("amp", "Amp", "amp-acp", &[])),
    row("auggie", "Auggie CLI", "auggie", &["--acp"]),
    row("autohand", "Autohand Code", "autohand", &["--acp"]),
    looked(Asks::Off, shared("bob", "Bob", "bob", &["acp"])),
    looked(Asks::Seen, row("cline", "Cline", "cline", &["--acp"])),
    row("codebuddy", "Codebuddy Code", "codebuddy", &["--acp"]),
    Builtin {
        fallback: Some(Fallback {
            needs: "codex",
            package: CODEX_ACP,
            earlier: &["@zed-industries/codex-acp"],
            env: "CODEX_PATH",
            missing: CODEX_ACP_MISSING,
            // The adapter runs the Codex CLI it bundles.
            runs_needs: false,
        }),
        iii_cli_env: CODEX_III_CLI_ENV,
        protocol: 2,
        moves_sessions: true,
        account_family: Some(CODEX_FAMILY),
        app_server: Some(Direct::Codex("codex")),
        // Its sandbox has no network there, so a command outside it is a
        // request; in `agent`, Codex reviews that itself.
        asks_in: &["workspace-write", "read-only"],
        asks: Asks::Seen,
        ..row("codex", "Codex", "codex-acp", &[])
    },
    row("copilot", "GitHub Copilot", "copilot", &["--acp"]),
    looked(
        Asks::Off,
        shared("cortex", "Cortex Code", "cortex", &["acp", "serve"]),
    ),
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
    looked(Asks::Off, shared("duo", "GitLab Duo", "duo", &["acp"])),
    looked(
        Asks::Off,
        row("fast-agent", "fast-agent", "fast-agent-acp", &["-x"]),
    ),
    looked(Asks::Seen, shared("fx", "fx", "fx", &["acp"])),
    row("gemini", "Gemini CLI", "gemini", &["--acp"]),
    row("glm-acp", "GLM ACP Agent", "glm-acp-agent", &[]),
    looked(Asks::Seen, row("goose", "goose", "goose", &["acp"])),
    row("grok", "Grok Build", "grok", &["agent", "stdio"]),
    row("harn", "Harn", "harn", &["serve", "acp"]),
    row("junie", "Junie", "junie", &["--acp=true"]),
    looked(Asks::Seen, row("kilo", "Kilo", "kilo", &["acp"])),
    row("kimchi", "Kimchi", "kimchi", &["--mode", "acp"]),
    row("kimi", "Kimi Code", "kimi", &["acp"]),
    // No engine is named: that is Kiro's choice, or the person's in its
    // settings. Version 3 rewrites the agent files of the one before.
    row("kiro", "Kiro CLI", "kiro-cli", &["acp"]),
    row("minimax", "MiniMax Code", "code-acp", &["acp"]),
    looked(
        Asks::Off,
        row("minion-code", "Minion Code", "minion-code", &["acp"]),
    ),
    Builtin {
        env: &[("MUSE_EXPERIMENTAL_ACP", "on")],
        asks: Asks::Off,
        ..shared("muse", "Muse Code", "muse", &["acp"])
    },
    Builtin {
        fallback: Some(Fallback {
            needs: "pi",
            package: PI_ACP,
            earlier: &[],
            env: "PI_ACP_PI_COMMAND",
            missing: PI_ACP_MISSING,
            runs_needs: true,
        }),
        app_server: Some(Direct::Pi("pi")),
        asks: Asks::Seen,
        ..row("pi", "pi", "pi-acp", &[])
    },
    looked(Asks::Off, shared("poolside", "Poolside", "pool", &["acp"])),
    row("qoder", "Qoder CLI", "qodercli", &["--acp"]),
    looked(
        Asks::Seen,
        row(
            "qwen",
            "Qwen Code",
            "qwen",
            &["--acp", "--experimental-skills"],
        ),
    ),
    looked(
        Asks::Off,
        shared("sigit", "siGit Code", "sigit", &["--acp"]),
    ),
    row("stakpak", "Stakpak", "stakpak", &["acp"]),
    looked(Asks::Seen, row("vibe", "Mistral Vibe", "vibe-acp", &[])),
    Builtin {
        env: &[("VT_ACP_ENABLED", "1"), ("VT_ACP_ZED_ENABLED", "1")],
        asks: Asks::Off,
        ..row("vtcode", "VT Code", "vtcode", &["acp"])
    },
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
        protocol: 1,
        moves_sessions: false,
        account_family: None,
        app_server: None,
        env: &[],
        shared_name: false,
        asks_in: &[],
        asks: Asks::Unchecked,
    }
}

const fn shared(
    key: &'static str,
    name: &'static str,
    command: &'static str,
    args: &'static [&'static str],
) -> Builtin {
    Builtin {
        shared_name: true,
        ..row(key, name, command, args)
    }
}

/// A row whose real program was looked at.
const fn looked(asks: Asks, row: Builtin) -> Builtin {
    Builtin { asks, ..row }
}

/// A file a recheck watches: its canonical path, and its length and modified
/// time.
pub type FileStamp = (Option<PathBuf>, Option<(u64, SystemTime)>);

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
    /// The fallback's `needs` as found, for a row found through it.
    pub needs: Option<PathBuf>,
    /// The row's `app_server` as found, with its stamp: a recheck watches it too.
    pub app_server: Option<FileStamp>,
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
    let stamped = |watched: &Path| {
        let stamp = std::fs::metadata(watched)
            .ok()
            .and_then(|m| Some((m.len(), m.modified().ok()?)));
        (std::fs::canonicalize(watched).ok(), stamp)
    };
    let found = |row: &Builtin, path: PathBuf, watched: &Path, fallback| {
        let (canonical, stamp) = stamped(watched);
        let app_server = row
            .app_server
            .and_then(|direct| find(&dirs, direct.program()));
        Found {
            key: row.key,
            app_server: app_server.as_deref().map(stamped),
            path,
            canonical,
            stamp,
            fallback,
            needs: fallback.then(|| watched.to_path_buf()),
        }
    };
    table
        .iter()
        .filter_map(|row| {
            if let Some(path) = find(&dirs, row.command) {
                return Some(found(row, path.clone(), &path, false));
            }
            let needs = find(&dirs, row.fallback?.needs)?;
            let npx = find(&dirs, NPX).unwrap_or_else(|| PathBuf::from(row.command));
            Some(found(row, npx, &needs, true))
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
    let entry = |key: &str| raw_agents.and_then(|a| a.get(key));
    let on = |key: &str| entry(key).is_some_and(|value| turns_on(key, value));
    let has_key = |key: &str| entry(key).is_some() && !on(key);
    let commands: Vec<&str> = raw_commands(raw).collect();
    let mut added: Vec<&Path> = Vec::new();
    // Found but skipped for an entry of the person's: never kept from `old`.
    let mut skipped: Vec<&str> = Vec::new();
    for found in found {
        let Some(row) = table.iter().find(|r| r.key == found.key) else {
            continue;
        };
        if row.asks == Asks::Off && !on(row.key) {
            skipped.push(row.key);
            continue;
        }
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
        let through = row
            .fallback
            .filter(|_| found.fallback && !found.runs_nothing());
        let args = match through {
            // `path` is UTF-8, so its ancestors are too.
            Some(fallback) => {
                let prefix = npx_prefix(Path::new(path)).to_str().unwrap_or("/");
                fallback_args(&fallback, prefix)
            }
            None => row.args.iter().map(|a| a.to_string()).collect(),
        };
        // Not the first of that name on the process's PATH, which can be another file.
        let needs = through
            .filter(|f| f.runs_needs)
            .zip(found.needs.as_deref().and_then(Path::to_str));
        let env = needs.map(|(f, needs)| (f.env.to_string(), needs.to_string()));
        let rows = row.env.iter().map(|(k, v)| (k.to_string(), v.to_string()));
        settings.agents.insert(
            row.key.to_string(),
            AgentEntry {
                key: row.key.to_string(),
                name: row.name.to_string(),
                command: path.to_string(),
                args,
                env: rows.chain(env).collect(),
                mode: None,
                cwd: None,
                disabled: false,
                builtin: true,
                protocol: row.protocol,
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
        // Turned off again, also while its file can't be looked for.
        if row.is_some_and(|r| r.asks == Asks::Off) && !on(key) {
            continue;
        }
        let fallback = fallback_of(table, entry).is_some();
        let file_name = Path::new(&entry.command).file_name();
        let declared = commands.iter().any(|c| {
            let same = !fallback && (*c == entry.command || Path::new(c).file_name() == file_name);
            same || row.is_some_and(|r| runs_by_name(c, r))
        }) || row.is_some_and(|r| runs_adapter(raw, r, declared));
        if !declared {
            let mut entry = entry.clone();
            // `old` may hold the `protocol_v2: false` downgrade.
            entry.protocol = row.map_or(entry.protocol, |r| r.protocol);
            settings.agents.insert(key.clone(), entry);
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
/// it is, after an `=` (`--package=<name>`) or `npm:` (an alias), under a
/// scope (`@you/<name>@1`), or as a folder in a path
/// (`…/node_modules/<name>/dist/index.js`).
pub(crate) fn names_package(arg: &str, name: &str) -> bool {
    // Only an option's `=`: a version range holds one too (`<name>@>=1`).
    let spec = match arg.split_once('=') {
        Some((option, v)) if option.starts_with('-') => v,
        _ => arg,
    };
    let spec = spec.rsplit_once("npm:").map_or(spec, |(_, v)| v);
    // A fork: the same name under a scope.
    let scoped = spec.strip_prefix('@').and_then(|s| s.split_once('/'));
    let named = [Some(spec), scoped.map(|(_, s)| s)]
        .into_iter()
        .flatten()
        .filter_map(|s| s.strip_prefix(name))
        .any(|rest| rest.is_empty() || rest.starts_with(['@', '/']));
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
            protocol: 1,
            moves_sessions: false,
            account_family: None,
            app_server: None,
            env: &[],
            shared_name: false,
            asks_in: &[],
            asks: Asks::Seen,
        },
        Builtin {
            key: "k2",
            name: "K2",
            command: "cli-b",
            args: &[],
            fallback: None,
            iii_cli_env: &[],
            protocol: 1,
            moves_sessions: false,
            account_family: None,
            app_server: None,
            env: &[],
            shared_name: false,
            asks_in: &[],
            asks: Asks::Seen,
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
            needs: None,
            app_server: None,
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
        assert_eq!(BUILTINS.len(), 43);
        let spot = [
            ("antigravity", "Antigravity", "agy", &["acp"][..]),
            ("codex", "Codex", "codex-acp", &[][..]),
            (
                "droid",
                "Factory Droid",
                "droid",
                &["exec", "--output-format", "acp-daemon"][..],
            ),
            ("glm-acp", "GLM ACP Agent", "glm-acp-agent", &[][..]),
            ("omp", "omp", "omp", &["acp"][..]),
            ("pi", "pi", "pi-acp", &[][..]),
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
                    protocol: row.protocol,
                    moves_sessions: row.moves_sessions,
                    account_family: row.account_family,
                    app_server: row.app_server,
                    env: &[],
                    shared_name: false,
                    asks_in: row.asks_in,
                    asks: row.asks,
                }
            );
        }
        // Names a person may have another program under.
        let shared = BUILTINS.iter().filter(|r| r.shared_name);
        let shared: Vec<_> = shared.map(|r| r.key).collect();
        assert_eq!(
            shared,
            ["bob", "cortex", "duo", "fx", "muse", "poolside", "sigit"]
        );
        // Only Codex's accounts are held by a worker (harness-hub W8).
        let on_accounts: Vec<_> = BUILTINS
            .iter()
            .filter_map(|r| r.account_family.map(|family| (r.key, family)))
            .collect();
        assert_eq!(on_accounts, [("codex", "codex")]);
        let v2: Vec<_> = BUILTINS
            .iter()
            .filter(|r| r.protocol == 2)
            .map(|r| r.key)
            .collect();
        assert_eq!(v2, ["codex"]);
        assert!(BUILTINS.iter().all(|r| r.protocol == 1 || r.protocol == 2));
        let with_fallback: Vec<_> = BUILTINS.iter().filter(|r| r.fallback.is_some()).collect();
        assert_eq!(with_fallback.len(), 2);
        assert_eq!(with_fallback[0].key, "codex");
        assert_eq!(
            with_fallback[0].fallback,
            Some(Fallback {
                needs: "codex",
                package: "@agentclientprotocol/codex-acp@2.18.0",
                earlier: &["@zed-industries/codex-acp"],
                env: "CODEX_PATH",
                missing: CODEX_ACP_MISSING,
                runs_needs: false,
            })
        );
        assert!(CODEX_ACP_MISSING.chars().count() <= 300);
        assert_eq!(with_fallback[1].key, "pi");
        assert_eq!(
            with_fallback[1].fallback,
            Some(Fallback {
                needs: "pi",
                package: "pi-acp@0.0.36",
                earlier: &[],
                env: "PI_ACP_PI_COMMAND",
                missing: PI_ACP_MISSING,
                runs_needs: true,
            })
        );
        assert!(PI_ACP_MISSING.chars().count() <= 300);
        let with_env: Vec<_> = BUILTINS
            .iter()
            .filter(|r| !r.iii_cli_env.is_empty())
            .collect();
        assert_eq!(with_env.len(), 1);
        assert_eq!(with_env[0].iii_cli_env, CODEX_III_CLI_ENV);
        assert!(CODEX_III_CLI_ENV[0].1.contains(r#""III_URL":"{III_URL}""#));
        assert_eq!(with_env[0].key, "codex");
        assert_eq!(BUILTINS[0].key, "antigravity");
        assert_eq!(BUILTINS[42].key, "vtcode");
        // Claude Code is the `claude-code` Chat harness of provider-claude-code, not a built-in.
        assert!(BUILTINS.iter().all(|r| r.key != "claude"));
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
            .skip_while(|l| *l != "| Key | Name | Command | Source | Asks first |")
            .skip(2);
        let rows: Vec<&str> = lines.take_while(|l| l.starts_with('|')).collect();
        let want: Vec<String> = BUILTINS
            .iter()
            .map(|r| {
                let command = std::iter::once(r.command)
                    .chain(r.args.iter().copied())
                    .collect::<Vec<_>>()
                    .join(" ");
                let env = r.env.iter().map(|(k, v)| format!("{k}={v} "));
                let mut command = format!("`{}{command}`", env.collect::<String>());
                if let Some(f) = r.fallback {
                    let args = fallback_args(&f, "<prefix>").join(" ");
                    command += &format!(
                        ", else `{NPX} {args}` when `{}` and `{NPX}` are found",
                        f.needs
                    );
                }
                let source = if ["antigravity", "omp", "opencode"].contains(&r.key) {
                    "Verified live"
                } else if r.key == "fx" {
                    "[fx.sh](https://fx.sh)"
                } else {
                    "ACP registry"
                };
                let asks = match r.asks {
                    Asks::Seen => "Yes",
                    Asks::Partly => "Partly",
                    Asks::Unchecked => "Not checked",
                    Asks::Off => "Not checked, off",
                };
                format!(
                    "| `{}` | {} | {command} | {source} | {asks} |",
                    r.key, r.name
                )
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
                    protocol: 1,
                    moves_sessions: false,
                    account_family: None,
                    app_server: None,
                    env: &[],
                    shared_name: false,
                    asks_in: &[],
                    asks: Asks::Seen,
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
                protocol: 1,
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
    fn a_row_s_variables_are_the_entry_s() {
        let table = [Builtin {
            env: &[("AGENT_SPEAKS_ACP", "on")],
            ..row("muse", "Muse Code", "muse", &["acp"])
        }];
        let files = [found("muse", "/bin/muse", "/bin/muse")];
        let raw = raw(json!({}));
        let mut settings = parse(&raw);
        merge(&mut settings, &raw, &table, &files, &[], &empty(), &|_| {
            false
        });
        let entry = &settings.agents["muse"];
        assert_eq!(entry.env["AGENT_SPEAKS_ACP"], "on");
        assert!(!shares_name(&table, entry));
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
    fn a_kept_builtin_takes_its_protocol_from_the_row() {
        // `protocol_v2: false` stored a v2 row's entry at 1; once on again, the
        // CLI missing for a moment must not keep it at 1.
        let dir = installed(&["codex", "codex-acp"]);
        let mut old = table_for(dir.path(), json!({}));
        old.agents.get_mut("codex").unwrap().protocol = 1;
        let raw = raw(json!({}));
        let mut s = parse(&raw);
        merge(&mut s, &raw, BUILTINS, &[], &[], &old, &|_| true);
        assert_eq!(s.agents["codex"].protocol, 2);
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

    /// `codex`, `npx` and `codex-acp`, those of `names` only, as
    /// executables in a new folder.
    fn installed(names: &[&str]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for name in names {
            write_exe(&dir.path().join(name));
        }
        dir
    }

    /// The real table's built-ins for the files in `dir`, merged with `value`.
    fn table_for(dir: &Path, value: Value) -> Settings {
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
    fn codex_and_npx_make_codex_run_through_npx() {
        let dir = installed(&["codex", "npx"]);
        let d = dir.path();
        // `codex` and `npx` of different lengths: the stamp is `codex`'s.
        std::fs::write(d.join("codex"), "#!/bin/sh\n# the codex CLI\nexit 0\n").unwrap();
        let agent_path = path_of(&[d]);
        let hits = detect(BUILTINS, Some(&agent_path));
        assert_eq!(hits.len(), 1, "{hits:?}");
        let hit = &hits[0];
        assert_eq!(hit.key, "codex");
        assert!(hit.fallback);
        assert_eq!(hit.path, d.join("npx"));
        let codex = d.join("codex");
        assert_eq!(hit.canonical, std::fs::canonicalize(&codex).ok());
        let len = std::fs::metadata(&codex).unwrap().len();
        assert_ne!(len, std::fs::metadata(d.join("npx")).unwrap().len());
        assert_eq!(hit.stamp.map(|(l, _)| l), Some(len));

        let s = table_for(d, json!({}));
        assert_eq!(builtins(&s), vec!["codex"]);
        assert_eq!(
            s.agents["codex"],
            AgentEntry {
                key: "codex".into(),
                name: "Codex".into(),
                command: d.join("npx").to_str().unwrap().into(),
                args: vec![
                    format!("--prefix={}", d.parent().unwrap().display()),
                    "-y".into(),
                    "@agentclientprotocol/codex-acp@2.18.0".into()
                ],
                env: Default::default(),
                mode: None,
                cwd: None,
                disabled: false,
                builtin: true,
                protocol: 2,
            }
        );
        assert_eq!(iii_cli_env(BUILTINS, &s.agents["codex"]), CODEX_III_CLI_ENV);
        assert!(moves_sessions(BUILTINS, &s.agents["codex"]));
    }

    #[test]
    fn the_adapter_found_wins_over_npx() {
        let dir = installed(&["codex", "npx", "codex-acp"]);
        let d = dir.path();
        let hits = detect(BUILTINS, Some(&path_of(&[d])));
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert!(!hits[0].fallback);
        let s = table_for(d, json!({}));
        let entry = &s.agents["codex"];
        assert_eq!(Path::new(&entry.command), d.join("codex-acp"));
        assert!(entry.args.is_empty());
        assert_eq!(iii_cli_env(BUILTINS, entry), CODEX_III_CLI_ENV);
    }

    #[test]
    fn npx_alone_is_no_agent() {
        for names in [&["npx"][..], &[][..]] {
            let dir = installed(names);
            let hits = detect(BUILTINS, Some(&path_of(&[dir.path()])));
            assert_eq!(hits, vec![], "{names:?}");
        }
        // The two in different folders of the agent PATH count.
        let (a, b) = (installed(&["codex"]), installed(&["npx"]));
        let hits = detect(BUILTINS, Some(&path_of(&[a.path(), b.path()])));
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].path, b.path().join("npx"));
    }

    #[test]
    fn claude_and_its_old_adapter_are_found_as_nothing() {
        // `claude` was the `claude` built-in's `needs`; neither it nor the
        // adapter's names make an agent now, with or without `npx`.
        let dir = installed(&["claude", "npx", "claude-agent-acp", "claude-code-acp"]);
        assert_eq!(detect(BUILTINS, Some(&path_of(&[dir.path()]))), vec![]);
        let s = table_for(dir.path(), json!({}));
        assert!(s.agents.is_empty(), "{:?}", s.agents);
    }

    #[test]
    fn codex_alone_makes_codex_that_runs_nothing_and_says_how_to_install() {
        let dir = installed(&["codex"]);
        let d = dir.path();
        let hits = detect(BUILTINS, Some(&path_of(&[d])));
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert!(hits[0].fallback);
        assert!(hits[0].runs_nothing());
        assert_eq!(
            hits[0].canonical,
            std::fs::canonicalize(d.join("codex")).ok()
        );

        let s = table_for(d, json!({}));
        assert_eq!(builtins(&s), vec!["codex"]);
        let entry = &s.agents["codex"];
        assert_eq!(entry.command, "codex-acp");
        assert!(entry.args.is_empty());
        assert!(fallback_of(BUILTINS, entry).is_none());
        let detail = missing_adapter(BUILTINS, entry).unwrap();
        assert_eq!(detail, CODEX_ACP_MISSING);
        assert!(detail.chars().count() <= 300);
        // The other forms run something.
        for names in [&["codex", "npx"][..], &["codex-acp"][..]] {
            let other = installed(names);
            let s = table_for(other.path(), json!({}));
            assert_eq!(
                missing_adapter(BUILTINS, &s.agents["codex"]),
                None,
                "{names:?}"
            );
        }
    }

    #[test]
    fn an_entry_that_runs_the_adapter_hides_codex_in_either_form() {
        let npx = installed(&["codex", "npx"]);
        let adapter = installed(&["codex", "npx", "codex-acp"]);
        let alone = installed(&["codex"]);
        let package = "@agentclientprotocol/codex-acp";
        for mine in [
            json!({"command": "npx", "args": ["-y", package]}),
            json!({"command": "npx", "args": ["-y", format!("{package}@2.12.0")]}),
            json!({"command": "bunx", "args": [package], "disabled": true}),
            json!({"command": "npx", "args": [package], "env": 5}),
            json!({"command": "codex-acp"}),
            json!({"command": "/opt/elsewhere/codex-acp", "disabled": true}),
            // The package after an `=`, as an alias, or as a folder in a path.
            json!({"command": "npx", "args": [format!("--package={package}"), "codex-acp"]}),
            json!({"command": "npm", "args": ["exec", format!("--package={package}@2.18.0"), "--", "codex-acp"]}),
            json!({"command": "npx", "args": ["-p", format!("cx@npm:{package}"), "cx"]}),
            json!({"command": "node", "args": [format!("/usr/lib/node_modules/{package}/dist/index.js")]}),
            // The adapter's earlier package.
            json!({"command": "npx", "args": ["-y", "@zed-industries/codex-acp"]}),
            // A wrapper script that points the adapter at a Codex CLI.
            json!({"command": "/home/u/bin/codex.sh", "env": {"CODEX_PATH": "/usr/bin/codex"}}),
        ] {
            for dir in [&npx, &adapter, &alone] {
                let s = table_for(dir.path(), json!({"agents": {"mine": mine}}));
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
            json!({"command": "codex"}),
            // The exact `npx` the built-in runs, running something else.
            json!({"command": found_npx.to_str().unwrap(), "args": ["cowsay"]}),
        ] {
            let s = table_for(npx.path(), json!({"agents": {"mine": mine}}));
            assert_eq!(builtins(&s), vec!["codex"], "{mine}");
        }
    }

    #[test]
    fn codex_through_npx_or_without_its_adapter_turns_off_as_every_builtin() {
        for names in [&["codex", "npx"][..], &["codex"][..]] {
            let dir = installed(names);
            for value in [
                json!({"agents": {"codex": {"disabled": true}}}),
                json!({"agents": {"codex": {"command": "/opt/bin/mine"}}}),
                json!({"auto_detect": false}),
            ] {
                let s = table_for(dir.path(), value.clone());
                assert_eq!(builtins(&s), Vec::<&str>::new(), "{names:?} {value}");
            }
        }
    }

    #[test]
    fn a_live_codex_stays_while_npx_and_the_adapter_are_missing() {
        for names in [&["codex", "npx"][..], &["codex", "codex-acp"][..]] {
            let dir = installed(names);
            let old = table_for(dir.path(), json!({}));
            for name in names.iter().skip(1) {
                std::fs::remove_file(dir.path().join(name)).unwrap();
            }
            let hits = detect(BUILTINS, Some(&path_of(&[dir.path()])));
            assert!(hits[0].runs_nothing(), "{names:?}");
            let merged_with = |live: bool| {
                let raw = raw(json!({}));
                let mut s = parse(&raw);
                merge(&mut s, &raw, BUILTINS, &hits, &[], &old, &|_| live);
                s.agents["codex"].clone()
            };
            assert_eq!(merged_with(true), old.agents["codex"], "{names:?}");
            assert_eq!(merged_with(false).command, "codex-acp", "{names:?}");
        }
    }

    #[test]
    fn codex_without_its_adapter_moves_to_npx_or_to_the_adapter_once_found() {
        for live in [false, true] {
            for names in [&["npx"][..], &["npx", "codex-acp"][..]] {
                let dir = installed(&["codex"]);
                let old = table_for(dir.path(), json!({}));
                for name in names {
                    write_exe(&dir.path().join(name));
                }
                let hits = detect(BUILTINS, Some(&path_of(&[dir.path()])));
                let raw = raw(json!({}));
                let mut s = parse(&raw);
                merge(&mut s, &raw, BUILTINS, &hits, &[], &old, &|_| live);
                let entry = &s.agents["codex"];
                let case = format!("{names:?} live {live}");
                if names.len() == 2 {
                    let adapter = dir.path().join("codex-acp");
                    assert_eq!(Path::new(&entry.command), adapter, "{case}");
                    assert!(entry.args.is_empty(), "{case}");
                } else if live {
                    assert_eq!(entry, &old.agents["codex"], "{case}");
                } else {
                    assert_eq!(Path::new(&entry.command), dir.path().join("npx"), "{case}");
                    assert_eq!(fallback_of(BUILTINS, entry).unwrap().package, CODEX_ACP);
                    // The adapter bundles its Codex: it is not told another.
                    assert!(entry.env.is_empty(), "{case}");
                }
            }
        }
    }

    #[test]
    fn codex_through_npx_kept_from_old_follows_the_same_rules() {
        let dir = installed(&["codex", "npx"]);
        let old = table_for(dir.path(), json!({}));
        let kept = |value: Value| {
            let raw = raw(value);
            let mut s = parse(&raw);
            merge(&mut s, &raw, BUILTINS, &[], &[], &old, &|_| true);
            builtins(&s)
                .into_iter()
                .map(String::from)
                .collect::<Vec<_>>()
        };
        assert_eq!(kept(json!({})), vec!["codex"]);
        // Another `npx` entry does not hide it; the adapter's package does.
        let other = json!({"agents": {"mine": {"command": "npx", "args": ["cowsay"]}}});
        assert_eq!(kept(other), vec!["codex"]);
        let found_npx = dir.path().join("npx");
        let exact = json!({"agents": {"mine": {"command": found_npx.to_str().unwrap(), "args": ["cowsay"]}}});
        assert_eq!(kept(exact), vec!["codex"]);
        let package = json!({"agents": {"mine": {"command": "npx", "args": [CODEX_ACP]}}});
        assert_eq!(kept(package), Vec::<String>::new());
        let earlier =
            json!({"agents": {"mine": {"command": "npx", "args": ["@zed-industries/codex-acp"]}}});
        assert_eq!(kept(earlier), Vec::<String>::new());
    }

    #[test]
    fn a_declared_file_inside_the_adapters_package_hides_codex() {
        let npx = installed(&["codex", "npx"]);
        let package = npx
            .path()
            .join("lib/node_modules/@agentclientprotocol/codex-acp/dist");
        std::fs::create_dir_all(&package).unwrap();
        write_exe(&package.join("index.js"));
        let links = tempfile::tempdir().unwrap();
        let link = links.path().join("cx-acp");
        std::os::unix::fs::symlink(package.join("index.js"), &link).unwrap();
        let s = table_for(
            npx.path(),
            json!({"agents": {"mine": {"command": link.to_str().unwrap()}}}),
        );
        assert_eq!(builtins(&s), Vec::<&str>::new());
    }

    #[test]
    fn an_own_codex_entry_is_not_the_builtin_and_gets_no_codex_config() {
        let npx = installed(&["codex", "npx"]);
        let own = table_for(
            npx.path(),
            json!({"agents": {"codex": {"command": "codex-acp"}}}),
        );
        assert!(!own.agents["codex"].builtin);
        assert!(iii_cli_env(BUILTINS, &own.agents["codex"]).is_empty());
        assert!(!moves_sessions(BUILTINS, &own.agents["codex"]));
    }

    #[test]
    fn only_codex_is_known_to_move_its_sessions() {
        let moving = BUILTINS.iter().filter(|r| r.moves_sessions);
        assert_eq!(moving.map(|r| r.key).collect::<Vec<_>>(), ["codex"]);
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
                "@agentclientprotocol/codex-acp@2.18.0"
            ]
        );
    }

    #[test]
    fn a_live_codex_stays_on_the_adapter_while_only_npx_is_found() {
        let adapter = installed(&["codex", "npx", "codex-acp"]);
        let old = table_for(adapter.path(), json!({}));
        assert!(fallback_of(BUILTINS, &old.agents["codex"]).is_none());
        std::fs::remove_file(adapter.path().join("codex-acp")).unwrap();
        let agent_path = path_of(&[adapter.path()]);
        let hits = detect(BUILTINS, Some(&agent_path));
        assert!(hits[0].fallback);
        let merged_with = |live: bool| {
            let raw = raw(json!({}));
            let mut s = parse(&raw);
            merge(&mut s, &raw, BUILTINS, &hits, &[], &old, &|_| live);
            s.agents["codex"].clone()
        };
        assert_eq!(merged_with(true), old.agents["codex"]);
        let moved = merged_with(false);
        assert_eq!(moved.command, adapter.path().join("npx").to_str().unwrap());
        assert!(fallback_of(BUILTINS, &moved).is_some());
    }

    /// A fork under a scope names the adapter too, with or without a version.
    #[test]
    fn a_scoped_fork_names_the_adapter() {
        let forks = [
            "@you/pi-acp",
            "@you/pi-acp@1.0.0",
            "--package=@you/pi-acp@1.0.0",
            "npm:@you/pi-acp@1",
            // A range holds an `=` of its own.
            "pi-acp@>=0.0.36",
            "--package=pi-acp@>=0.0.36",
        ];
        for arg in forks {
            assert!(names_package(arg, "pi-acp"), "{arg}");
        }
        let others = [
            "@you/pi-acp-extra@1.0.0",
            "pi-acp-extra",
            "@you/my-pi-acp@1.0.0",
            // A folder, not a package under a scope.
            "/srv/pi-acp@staging/run.js",
        ];
        for arg in others {
            assert!(!names_package(arg, "pi-acp"), "{arg}");
        }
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
