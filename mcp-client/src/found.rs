//! The MCP servers Claude Code and Codex have in their own config files, for
//! the import dialog. Read only when a person asks for it, never written, and
//! answered without a single value that could be a secret: [`withhold`] says
//! what is shown, and everything else is a [`Need`] the person fills in.
//!
//! Nothing here logs, and no error of a parser leaves this module: both would
//! quote the file.

mod entry;
mod search;
mod withhold;

use std::path::{Path, PathBuf};
use std::time::Duration;

use schemars::JsonSchema;
use serde::Serialize;
use serde_json::{Map, Value};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::time::{Instant, timeout_at};

use search::{Event, Search};

const CLAUDE: &str = "Claude Code";
const CODEX: &str = "Codex";
/// A project, or a path a server names, may be on a disk that does not answer.
const LIMIT: Duration = Duration::from_secs(20);

#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct FoundServers {
    /// The files looked at: each agent's own, then those of its projects that
    /// exist.
    pub files: Vec<FoundFile>,
    /// Project folders not looked into: past the limit, not reached in time,
    /// or on Windows somewhere else than on a drive.
    pub projects_skipped: usize,
    pub servers: Vec<FoundServer>,
    /// Servers left out of files that have too many.
    pub servers_skipped: usize,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct FoundFile {
    pub agent: String,
    /// The home folder written as `~`.
    pub file: String,
    pub state: FileState,
}

impl FoundFile {
    /// A file is this until the search says otherwise.
    fn unanswered(agent: &str, file: String) -> FoundFile {
        FoundFile {
            agent: agent.into(),
            file,
            state: FileState::TimedOut,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FileState {
    Read,
    Absent,
    Unreadable,
    /// No answer in time: some or all of its servers are missing.
    TimedOut,
    /// Not the JSON or TOML it should be.
    Invalid,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct FoundServer {
    /// The agent's name for it; empty when that may not be a name.
    pub name: String,
    /// Every file that has this server, exactly the same.
    pub places: Vec<Place>,
    /// The entry to import, `""` at the path of each need. Empty with
    /// `skipped`.
    pub entry: Map<String, Value>,
    /// Where it connects or what it runs, `…` for what is withheld.
    pub target: String,
    pub needs: Vec<Need>,
    pub left_out: Vec<LeftOut>,
    pub notes: Vec<String>,
    /// Why it cannot be imported.
    pub skipped: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Place {
    pub agent: String,
    pub file: String,
    /// The folder of the one project that has it.
    pub project: Option<String>,
}

/// A value that stays in the agent's file.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Need {
    /// JSON pointer into the entry.
    pub path: String,
    pub label: String,
    /// Whether what is typed goes to the vault.
    pub secret: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct LeftOut {
    pub field: String,
    pub note: Option<String>,
}

/// Where the agents keep their files.
#[derive(Debug, Clone, Default)]
pub struct Homes {
    pub home: Option<PathBuf>,
    pub claude: Option<PathBuf>,
    pub codex: Option<PathBuf>,
}

impl Homes {
    pub fn from_env() -> Homes {
        let folder = |name| {
            std::env::var_os(name)
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
        };
        Homes {
            home: folder("HOME").or_else(|| folder("USERPROFILE")),
            claude: folder("CLAUDE_CONFIG_DIR"),
            codex: folder("CODEX_HOME"),
        }
    }

    /// Next to `~/.claude`, not in it, unless `CLAUDE_CONFIG_DIR` says where.
    fn claude_json(&self) -> Option<PathBuf> {
        let folder = self.claude.as_ref().or(self.home.as_ref())?;
        Some(folder.join(".claude.json"))
    }

    fn codex_toml(&self) -> Option<PathBuf> {
        let folder = self.codex.clone();
        let folder = folder.or_else(|| Some(self.home.as_ref()?.join(".codex")))?;
        Some(folder.join("config.toml"))
    }

    /// Each agent's own file, in the order they are read.
    fn own_files(&self) -> Vec<FoundFile> {
        let files = [(CLAUDE, self.claude_json()), (CODEX, self.codex_toml())];
        let files = files.into_iter().filter_map(|(agent, path)| {
            let file = self.shown(&path?);
            Some(FoundFile::unanswered(agent, file))
        });
        files.collect()
    }

    fn shown(&self, path: &Path) -> String {
        let home = self.home.as_deref();
        match home.and_then(|home| path.strip_prefix(home).ok()) {
            Some(rest) if rest.as_os_str().is_empty() => "~".into(),
            Some(rest) => format!("~/{}", rest.display()),
            None => path.display().to_string(),
        }
    }
}

/// Looks under `homes` until [`LIMIT`], and answers with what was found by
/// then. The search has a thread of its own, which nothing waits for: one
/// stuck on a dead disk would keep the runtime, and so the worker, from ending.
pub async fn look(homes: Homes) -> Result<FoundServers, String> {
    let deadline = Instant::now() + LIMIT;
    let (tx, rx) = unbounded_channel();
    let files = homes.own_files();
    std::thread::Builder::new()
        .name("found-servers".into())
        .spawn(move || Search::new(homes, tx).run())
        .map_err(|_| "Could not look through the agents' config files")?;
    Ok(collect(files, rx, deadline).await)
}

async fn collect(
    files: Vec<FoundFile>,
    mut events: UnboundedReceiver<Event>,
    deadline: Instant,
) -> FoundServers {
    let mut found = FoundServers {
        files,
        ..FoundServers::default()
    };
    loop {
        match timeout_at(deadline, events.recv()).await {
            Ok(Some(event)) => event.apply(&mut found),
            Ok(None) => {
                // The search ended without a word on these: it failed there.
                let left = found.files.iter_mut();
                for file in left.filter(|file| file.state == FileState::TimedOut) {
                    file.state = FileState::Unreadable;
                }
                return found;
            }
            Err(_) => return found,
        }
    }
}

#[cfg(test)]
mod tests;
