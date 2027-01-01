//! What a person sees before they install an agent. Their yes is to exactly
//! this: its fingerprint covers every field.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::fetch::Seen;
use super::npm::{FromNpm, Locked};
use super::record::{can_be_key, free_folder};
use super::unpack::Form;
use super::{Agent, Download, Launch, Package, Platform};

const FIRST_START: &str = "iii starts it right after the install, and later by itself too, such as each time iii's worker for agents starts, to learn its models. From the first start on it can do on this computer whatever you can, whatever folder it is in.";
const SIGNATURE: &str = "Who signed its program file, if anybody did, shows after the download.";
const NPM: &str = "iii can't tell who made these packages: npm only holds each one against its checksum, and a script has no signature.";

const LIBRARY: &str = "It is a library, not a program: a program of iii's own, part of its worker for agents, starts with the Node.js of this computer and loads it.";

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Page {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub authors: Vec<String>,
    pub license: Option<String>,
    pub website: Option<String>,
    pub repository: Option<String>,
    /// The iii harness that runs this agent: use that one.
    pub harness: Option<String>,
    /// The computer the agent would be installed on.
    pub computer: Option<String>,
    /// What would be downloaded and started. None when nothing can be.
    pub program: Option<Program>,
    /// Why it can't be installed, for the person. None: it can.
    pub refusal: Option<String>,
    /// What else to know before a yes, one sentence each.
    pub notes: Vec<String>,
    /// Of everything above.
    pub fingerprint: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Program {
    /// Of the file, or of the first package when it comes from npm.
    pub address: String,
    /// Where its redirects end, without the query, which can carry a
    /// signature that is another one each time.
    pub ends_at: Option<String>,
    pub size: Option<u64>,
    /// The checksum the list names. From npm, each package has its own.
    pub sha256: Option<String>,
    /// Set when it comes from npm.
    pub npm: Option<FromNpm>,
    /// The folder it would go to.
    pub folder: String,
    /// The file in that folder that is started, and its arguments. Empty for
    /// a library, which a program of iii's own loads: a note says so.
    pub command: Vec<String>,
    pub env: BTreeMap<String, String>,
}

/// Where an agent comes from on one computer.
pub(super) enum Way<'a> {
    Download(&'a Download),
    Npm(&'a Package),
}

/// What was asked for a page, of whoever has the agent.
pub(super) enum Asked {
    /// The publisher's server, about the download.
    Publisher(Result<Seen, String>),
    /// npm, for all that comes along.
    Npm(Result<Arc<Locked>, String>),
}

/// The page of `agent` for a computer of the platform `here`. `asked`: None
/// when nobody was, because it can't be installed here anyway.
pub(super) fn page(
    agent: &Agent,
    here: Option<Platform>,
    asked: Option<&Asked>,
    folder: &Path,
    computer: Option<String>,
    automatic: bool,
) -> Page {
    let refusal = agent.refusal(here).or_else(|| match asked {
        Some(Asked::Publisher(Err(error))) => {
            Some(format!("The download can't be reached. {error}"))
        }
        Some(Asked::Npm(Err(error))) => Some(error.clone()),
        _ => None,
    });
    let program = match (agent.way(here), asked) {
        (Ok(Way::Npm(package)), Some(Asked::Npm(Ok(locked)))) => {
            Some(npm_program(agent, package, locked, folder, automatic))
        }
        (Ok(Way::Npm(_)), _) => None,
        // One that can't be installed is shown all the same.
        (_, asked) => agent.download_here(here).map(|download| {
            let seen = match asked {
                Some(Asked::Publisher(Ok(seen))) => Some(seen),
                _ => None,
            };
            program(agent, download, seen, folder, automatic)
        }),
    };
    let mut notes = Vec::new();
    if refusal.is_none() {
        notes.push(FIRST_START.to_string());
        match program.as_ref().and_then(|program| program.npm.as_ref()) {
            Some(npm) => {
                notes.push(NPM.to_string());
                notes.extend(scripts(npm.scripts));
            }
            None if here.is_some_and(Platform::is_mac) => notes.push(SIGNATURE.to_string()),
            None => {}
        }
        if let Some(Asked::Npm(Ok(locked))) = asked {
            notes.extend(missing(&locked.missing().collect::<Vec<_>>()));
        }
        if let Some(own) = agent.own {
            notes.push(LIBRARY.to_string());
            notes.extend(own.notes.iter().map(|note| note.to_string()));
        }
    }
    let mut page = Page {
        id: agent.id.clone(),
        name: agent.name.clone(),
        version: agent.version.clone(),
        description: agent.description.clone(),
        authors: agent.authors.clone(),
        license: agent.license.clone(),
        website: agent.website.clone(),
        repository: agent.repository.clone(),
        harness: agent.harness.map(str::to_string),
        computer,
        program,
        refusal,
        notes,
        fingerprint: String::new(),
    };
    page.fingerprint = fingerprint(&page);
    page
}

/// What to know about packages that want to run something of their own.
fn scripts(count: usize) -> Option<String> {
    let who = match count {
        0 => return None,
        1 => "One of its packages wants".to_string(),
        n => format!("{n} of its packages want"),
    };
    Some(format!(
        "{who} to run something when it is installed. iii doesn't let that happen, so the agent may not start."
    ))
}

/// What to know about optional packages npm couldn't get.
fn missing(names: &[&str]) -> Option<String> {
    let more = names.len().saturating_sub(3);
    let named = names.iter().take(3).copied().collect::<Vec<_>>().join(", ");
    let named = match more {
        0 => named,
        more => format!("{named} and {more} more"),
    };
    (!names.is_empty()).then(|| {
        format!(
            "npm couldn't get what it calls optional: {named}. The agent may not start or work without it. Look at this page again in a minute: it may only have been the connection."
        )
    })
}

fn npm_program(
    agent: &Agent,
    package: &Package,
    locked: &Locked,
    folder: &Path,
    automatic: bool,
) -> Program {
    let npm = locked.shown();
    Program {
        address: locked.address().to_string(),
        ends_at: None,
        size: None,
        sha256: None,
        folder: folder_for(agent, &npm.list, folder, automatic),
        npm: Some(npm),
        command: (locked.command())
            .map(|program| command(program, &package.launch))
            .unwrap_or_default(),
        env: package.launch.env.clone(),
    }
}

/// A folder nobody has yet, for this version with this checksum.
fn folder_for(agent: &Agent, sum: &str, folder: &Path, automatic: bool) -> String {
    // A trial must not change the fingerprint of a page opened during it.
    let suffix = if automatic { "-update" } else { "" };
    let version = format!("{}-{}{suffix}", agent.version, sum.get(..12).unwrap_or(sum));
    let folder = free_folder(folder, &agent.id, &version);
    folder.display().to_string()
}

fn command(program: &str, launch: &Launch) -> Vec<String> {
    let program = std::iter::once(program.to_string());
    program.chain(launch.args.iter().cloned()).collect()
}

fn program(
    agent: &Agent,
    download: &Download,
    seen: Option<&Seen>,
    folder: &Path,
    automatic: bool,
) -> Program {
    let sum = download.sha256.as_deref().unwrap_or("unchecked");
    Program {
        address: download.address.clone(),
        ends_at: seen.map(|seen| without_query(&seen.address)),
        size: seen.and_then(|seen| seen.size),
        sha256: download.sha256.clone(),
        npm: None,
        folder: folder_for(agent, sum, folder, automatic),
        command: command(&download.command, &download.launch),
        env: download.launch.env.clone(),
    }
}

pub(super) fn without_query(address: &str) -> String {
    let end = address.find(['?', '#']).unwrap_or(address.len());
    address[..end].to_string()
}

fn fingerprint(page: &Page) -> String {
    let text = serde_json::to_string(page).expect("a page serializes");
    format!("{:x}", Sha256::digest(text))
}

impl Agent {
    pub(super) fn download_here(&self, here: Option<Platform>) -> Option<&Download> {
        self.download(here?)
    }

    /// Why this agent can't be installed on a computer of the platform
    /// `here`, whatever its publisher's server says.
    pub fn refusal(&self, here: Option<Platform>) -> Option<String> {
        self.way(here).err().map(str::to_string)
    }

    /// Where this agent comes from on a computer of the platform `here`: its
    /// publisher's own download, else npm. The error is why neither can be.
    pub(super) fn way(&self, here: Option<Platform>) -> Result<Way<'_>, &'static str> {
        if self.harness.is_some() {
            return Err("iii runs this agent in a harness of its own. Use that one.");
        }
        if !can_be_key(&self.id) {
            return Err("Its id is too long, or has characters iii can't use in a name.");
        }
        let why = match self.download_here(here) {
            Some(download) if download.sha256.is_none() => {
                "Its publisher names no checksum, so nobody can check whether the file arrives as published."
            }
            Some(download) if Form::of(&download.address).is_none() => {
                "It is packed in a way iii can't unpack."
            }
            Some(download) => return Ok(Way::Download(download)),
            None if self.python.is_some() => {
                "It comes from Python's package index, which iii can't install from yet."
            }
            None => "Its publisher has no version for this computer.",
        };
        match &self.npm {
            // npm starts through a script there, which iii can't start.
            Some(_) if here.is_some_and(Platform::is_windows) => {
                Err("It comes from npm, which iii can't install from on Windows yet.")
            }
            Some(package) => Ok(Way::Npm(package)),
            None => Err(why),
        }
    }
}
