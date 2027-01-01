//! The public list of ACP agents (<https://agentclientprotocol.com>), read
//! into what iii can offer.
//!
//! The list is somebody else's text, and every program in it is somebody
//! else's program. So nothing here is run, and what a person reads before
//! they say yes is exactly what would run: text for showing loses characters
//! that can't be seen, and an address, a command, an argument or a variable
//! that holds one drops its agent.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use serde_json::Value;

use crate::builtin::names_package;
use crate::config::{CLAUDE_CODE_ADAPTER, CLAUDE_CODE_ADAPTER_ENV};

mod bring;
mod check;
pub(crate) mod events;
pub mod fetch;
pub mod install;
pub mod npm;
pub mod own;
pub mod page;
mod platform;
pub(crate) mod record;
pub(crate) mod seal;
mod search;
pub mod shelf;
pub mod signature;
mod unpack;
mod updates;

pub use platform::Platform;
pub use search::Found;

/// The whole list, in bytes. Today's is under 80 KB.
pub const MAX_LIST: usize = 4 << 20;
const MAX_AGENTS: usize = 1_000;

/// Codex's adapter, under any scope and in any file's name. iii runs one
/// version of it that it was tested with, so the list never brings another.
const CODEX_ADAPTER: &str = "codex-acp";

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Registry {
    pub agents: Vec<Agent>,
    pub left_out: Vec<LeftOut>,
}

/// An entry iii can't use. The rest of the list stays.
#[derive(Debug, Clone, PartialEq)]
pub struct LeftOut {
    /// The entry's id where it has a usable one, else its place in the list.
    pub entry: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Agent {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub authors: Vec<String>,
    pub license: Option<String>,
    pub website: Option<String>,
    pub repository: Option<String>,
    pub icon: Option<String>,
    pub downloads: BTreeMap<Platform, Download>,
    /// From npm.
    pub npm: Option<Package>,
    /// From Python's package index.
    pub python: Option<Package>,
    /// The Chat harness iii has for this agent. It is shown and leads there,
    /// and is not installed from here.
    pub harness: Option<&'static str>,
    /// Set for one of iii's own, which isn't in the list.
    pub own: Option<&'static own::Own>,
}

/// A program for one platform.
#[derive(Debug, Clone, PartialEq)]
pub struct Download {
    pub address: String,
    /// Lower case. None: nobody can check what arrives.
    pub sha256: Option<String>,
    /// The program inside the archive, its folders separated by `/`.
    pub command: String,
    pub launch: Launch,
}

/// A package at one exact version.
#[derive(Debug, Clone, PartialEq)]
pub struct Package {
    pub name: String,
    pub version: String,
    pub launch: Launch,
    /// iii's own program loads it: it needn't have one to start.
    pub library: bool,
}

/// What the program is started with.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Launch {
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct RawList {
    agents: Vec<Value>,
}

#[derive(Deserialize)]
struct RawAgent {
    id: String,
    name: String,
    version: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    authors: Vec<String>,
    license: Option<String>,
    website: Option<String>,
    repository: Option<String>,
    icon: Option<String>,
    distribution: RawDistribution,
}

#[derive(Deserialize)]
struct RawDistribution {
    #[serde(default)]
    binary: BTreeMap<String, RawDownload>,
    npx: Option<RawPackage>,
    uvx: Option<RawPackage>,
}

#[derive(Deserialize)]
struct RawDownload {
    archive: String,
    cmd: String,
    sha256: Option<String>,
    #[serde(flatten)]
    launch: Launch,
}

#[derive(Deserialize)]
struct RawPackage {
    package: String,
    #[serde(flatten)]
    launch: Launch,
}

impl Registry {
    /// Fails only when the text is no list at all.
    pub fn read(text: &[u8]) -> Result<Self, String> {
        if text.len() > MAX_LIST {
            return Err(format!("The list is larger than {MAX_LIST} bytes."));
        }
        let raw: RawList =
            serde_json::from_slice(text).map_err(|e| format!("Not a list of agents: {e}"))?;
        if raw.agents.len() > MAX_AGENTS {
            return Err(format!("The list has more than {MAX_AGENTS} agents."));
        }
        let mut registry = Self::default();
        let mut seen = BTreeSet::new();
        for (index, value) in raw.agents.into_iter().enumerate() {
            let entry = value["id"]
                .as_str()
                .filter(|id| check::is_id(id))
                .map_or_else(|| format!("entry {}", index + 1), str::to_string);
            match agent(value) {
                Ok(None) => {}
                // Two agents under one id: the page would show one of them
                // and the install could take the other.
                Ok(Some(agent)) if !seen.insert(agent.id.clone()) => {
                    registry.agents.retain(|a| a.id != agent.id);
                    registry.left_out.push(LeftOut {
                        entry,
                        reason: "Its id is in the list more than once.".into(),
                    });
                }
                Ok(Some(agent)) => registry.agents.push(agent),
                Err(reason) => registry.left_out.push(LeftOut { entry, reason }),
            }
        }
        Ok(registry)
    }

    /// With iii's own agents, which win over one of the same id.
    fn with(mut self, all: &'static [own::Own]) -> Self {
        self.agents
            .retain(|agent| own::find(all, &agent.id).is_none());
        self.agents.extend(all.iter().map(own::Own::agent));
        self
    }

    pub fn agent(&self, id: &str) -> Option<&Agent> {
        self.agents.iter().find(|agent| agent.id == id)
    }
}

/// None for one iii never offers.
fn agent(value: Value) -> Result<Option<Agent>, String> {
    let raw: RawAgent = serde_json::from_value(value)
        .map_err(|e| format!("It doesn't have the form of an agent: {e}"))?;
    if words(&raw).any(|word| word.to_ascii_lowercase().contains(CODEX_ADAPTER)) {
        return Ok(None);
    }
    let claude = words(&raw).any(|word| CLAUDE_CODE_ADAPTER.iter().any(|n| names_package(word, n)))
        || launches(&raw).any(|l| l.env.contains_key(CLAUDE_CODE_ADAPTER_ENV));
    if !check::is_id(&raw.id) {
        return Err("Its id may only have small letters, digits, `.`, `_` and `-`.".into());
    }
    if !check::is_version(&raw.version) {
        return Err("Its version can't be a folder's name.".into());
    }
    let name = check::shown(&raw.name, 160);
    if name.is_empty() {
        return Err("It has no name.".into());
    }
    let mut downloads = BTreeMap::new();
    for (platform, raw) in raw.distribution.binary {
        // One iii doesn't know is for a computer it doesn't run on.
        if let Some(platform) = Platform::parse(&platform) {
            downloads.insert(platform, download(raw)?);
        }
    }
    let npm = raw.distribution.npx.map(|p| package(p, check::npm_package));
    let python = raw
        .distribution
        .uvx
        .map(|p| package(p, check::python_package));
    Ok(Some(Agent {
        id: raw.id,
        name,
        version: raw.version,
        description: check::shown(&raw.description, 1_024),
        authors: raw
            .authors
            .iter()
            .take(16)
            .map(|author| check::shown(author, 160))
            .filter(|author| !author.is_empty())
            .collect(),
        license: raw
            .license
            .map(|license| check::shown(&license, 128))
            .filter(|license| !license.is_empty()),
        // Only links and a picture: without a usable one the agent stays.
        website: raw.website.filter(|url| check::is_address(url)),
        repository: raw.repository.filter(|url| check::is_address(url)),
        icon: raw.icon.filter(|url| check::is_address(url)),
        downloads,
        npm: npm.transpose()?,
        python: python.transpose()?,
        harness: claude.then_some("claude-code"),
        own: None,
    }))
}

fn launches(raw: &RawAgent) -> impl Iterator<Item = &Launch> {
    let ways = &raw.distribution;
    let packages = ways.npx.iter().chain(&ways.uvx);
    ways.binary
        .values()
        .map(|d| &d.launch)
        .chain(packages.map(|p| &p.launch))
}

/// Where an entry can name the program it runs: its id, its package, its
/// command, the address it downloads and its arguments.
fn words(raw: &RawAgent) -> impl Iterator<Item = &str> {
    let ways = &raw.distribution;
    let packages = ways.npx.iter().chain(&ways.uvx);
    let downloads = ways.binary.values();
    std::iter::once(raw.id.as_str())
        .chain(packages.map(|p| p.package.as_str()))
        .chain(downloads.flat_map(|d| [d.cmd.trim_end_matches(".exe"), d.archive.as_str()]))
        .chain(launches(raw).flat_map(|l| l.args.iter().map(String::as_str)))
}

fn download(raw: RawDownload) -> Result<Download, String> {
    if !check::is_address(&raw.archive) {
        return Err("A download's address isn't a plain https address.".into());
    }
    let sha256 = raw.sha256.map(|sum| sum.to_ascii_lowercase());
    if sha256.as_deref().is_some_and(|sum| !check::is_sha256(sum)) {
        return Err("A download's checksum isn't a SHA-256.".into());
    }
    Ok(Download {
        address: raw.archive,
        sha256,
        command: check::inner_path(&raw.cmd)
            .ok_or("A command isn't a file inside its download.")?,
        launch: launch(raw.launch)?,
    })
}

fn package(raw: RawPackage, split: fn(&str) -> Option<(&str, &str)>) -> Result<Package, String> {
    let (name, version) = split(&raw.package).ok_or("A package doesn't name one exact version.")?;
    Ok(Package {
        name: name.into(),
        version: version.into(),
        launch: launch(raw.launch)?,
        library: false,
    })
}

fn launch(launch: Launch) -> Result<Launch, String> {
    let Launch { args, env } = &launch;
    if args.len() > 64 || !args.iter().all(|arg| check::is_plain(arg)) {
        return Err("An argument is too long or has characters that can't be seen.".into());
    }
    if env.len() > 64 {
        return Err("It sets too many variables.".into());
    }
    for (name, value) in env {
        if !check::may_set(name) {
            let name = check::shown(name, 64);
            return Err(format!(
                "It sets the variable `{name}`, which an agent can't bring along."
            ));
        }
        if !check::is_plain(value) {
            return Err("A variable is too long or has characters that can't be seen.".into());
        }
    }
    Ok(launch)
}

#[cfg(test)]
mod tests;
