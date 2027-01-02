//! The search itself: reads the files one after the other and tells of each
//! thing as it is found, so what was found stays when a disk stops answering.

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::Path;

use serde::Deserialize;
use serde_json::Value;
use tokio::sync::mpsc::UnboundedSender;

use super::{CLAUDE, CODEX, FileState, FoundFile, FoundServer, FoundServers, Homes, Place};
use super::{entry, withhold, withhold::Paths};

/// A file past this is something else.
const MAX_FILE_BYTES: u64 = 20 * 1024 * 1024;
/// The most project folders looked into for a `.mcp.json`.
const MAX_PROJECTS: usize = 200;
/// The most servers taken from one file.
const MAX_SERVERS: usize = 200;

/// One step of the search.
#[derive(Debug)]
pub(super) enum Event {
    /// So many project folders are to be looked into.
    Projects(usize),
    /// One of them needs no look: it is gone.
    Gone,
    /// The next of them is looked into for this file.
    Project(FoundFile),
    /// The file at this place in the list was read, or why not. `None` when
    /// there is none to speak of.
    Done(usize, Option<FileState>),
    Server(FoundServer),
    /// So many servers of a file are left out.
    Left(usize),
    /// The server at this place in the list is here too.
    Also(usize, Place),
}

impl Event {
    pub(super) fn apply(self, found: &mut FoundServers) {
        match self {
            Event::Projects(count) => found.projects_skipped = count,
            Event::Gone => found.projects_skipped -= 1,
            Event::Project(file) => {
                found.projects_skipped -= 1;
                found.files.push(file);
            }
            Event::Done(at, Some(state)) => found.files[at].state = state,
            Event::Done(at, None) => {
                found.files.remove(at);
            }
            Event::Left(count) => found.servers_skipped += count,
            Event::Server(server) => found.servers.push(server),
            Event::Also(at, place) => found.servers[at].places.push(place),
        }
    }
}

/// The parts of the files that are read; all else is skipped while parsing.
#[derive(Default, Deserialize)]
struct ClaudeFile {
    #[serde(default, rename = "mcpServers")]
    servers: Value,
    #[serde(default)]
    projects: Option<BTreeMap<String, ProjectFile>>,
}

/// A project in `.claude.json`, and a project's own `.mcp.json`.
#[derive(Default, Deserialize)]
struct ProjectFile {
    #[serde(default, rename = "mcpServers")]
    servers: Value,
}

#[derive(Default, Deserialize)]
struct CodexFile {
    #[serde(default)]
    mcp_servers: Value,
}

fn from_json<T: for<'de> Deserialize<'de>>(text: &str) -> Option<T> {
    serde_json::from_str(text).ok()
}

fn from_toml<T: for<'de> Deserialize<'de>>(text: &str) -> Option<T> {
    toml::from_str(text).ok()
}

fn read<T>(path: &Path, parse: fn(&str) -> Option<T>) -> Result<T, FileState> {
    let meta = std::fs::metadata(path).map_err(|e| match e.kind() {
        ErrorKind::NotFound => FileState::Absent,
        _ => FileState::Unreadable,
    })?;
    // A pipe would never end.
    if !meta.is_file() || meta.len() > MAX_FILE_BYTES {
        return Err(FileState::Unreadable);
    }
    let text = std::fs::read_to_string(path).map_err(|_| FileState::Unreadable)?;
    parse(text.trim_start_matches('\u{feff}')).ok_or(FileState::Invalid)
}

pub(super) struct Search {
    homes: Homes,
    tx: UnboundedSender<Event>,
    /// Each server told of, as its file has it.
    seen: Vec<(String, Value)>,
    /// Where the next file is in the list.
    next: usize,
    /// How many servers this file has given.
    taken: usize,
    paths: Paths,
}

impl Search {
    pub(super) fn new(homes: Homes, tx: UnboundedSender<Event>) -> Search {
        Search {
            homes,
            tx,
            seen: Vec::new(),
            next: 0,
            taken: 0,
            paths: Paths::default(),
        }
    }

    /// Each agent's own file first, in the order of [`Homes::own_files`]: a
    /// project that does not answer hides no other agent's servers.
    pub(super) fn run(mut self) {
        let mut folders = Vec::new();
        if let Some(path) = self.homes.claude_json() {
            folders = self.claude(&path);
        }
        if let Some(path) = self.homes.codex_toml() {
            let (found, state) = opened(read::<CodexFile>(&path, from_toml));
            let place = self.place(CODEX, &path, None);
            self.add(found.mcp_servers, place);
            self.done(Some(state));
        }
        self.projects(&folders);
    }

    fn tell(&self, event: Event) {
        // Nobody listens past the deadline.
        let _ = self.tx.send(event);
    }

    fn done(&mut self, state: Option<FileState>) {
        self.tell(Event::Done(self.next, state));
        self.taken = 0;
        if state.is_some() {
            self.next += 1;
        }
    }

    /// Claude Code's own file. Returns its project folders.
    fn claude(&mut self, path: &Path) -> Vec<String> {
        let (found, state) = opened(read::<ClaudeFile>(path, from_json));
        let projects = found.projects.unwrap_or_default();
        let folders = projects.keys().filter(|f| Path::new(f).is_absolute());
        let folders: Vec<String> = folders.cloned().collect();
        self.tell(Event::Projects(folders.len()));
        self.add(found.servers, self.place(CLAUDE, path, None));
        for (folder, project) in projects {
            self.add(project.servers, self.place(CLAUDE, path, Some(&folder)));
        }
        self.done(Some(state));
        folders
    }

    /// The `.mcp.json` of each project folder that exists.
    fn projects(&mut self, folders: &[String]) {
        let mut looked = 0;
        for folder in folders {
            if self.tx.is_closed() {
                return;
            }
            let path = Path::new(folder).join(".mcp.json");
            if !withhold::may_touch(&path) {
                continue;
            }
            if looked == MAX_PROJECTS {
                if gone(folder) {
                    self.tell(Event::Gone);
                }
                continue;
            }
            let file = FoundFile::unanswered(CLAUDE, self.homes.shown(&path));
            self.tell(Event::Project(file));
            if gone(folder) {
                self.done(None);
                continue;
            }
            looked += 1;
            let (found, state) = opened(read::<ProjectFile>(&path, from_json));
            self.add(found.servers, self.place(CLAUDE, &path, Some(folder)));
            // Most projects have none.
            self.done(Some(state).filter(|state| *state != FileState::Absent));
        }
    }

    fn place(&self, agent: &str, file: &Path, project: Option<&str>) -> Place {
        Place {
            agent: agent.into(),
            file: self.homes.shown(file),
            project: project.map(|project| self.homes.shown(Path::new(project))),
        }
    }

    fn add(&mut self, servers: Value, place: Place) {
        let Value::Object(servers) = servers else {
            return;
        };
        let room = MAX_SERVERS - self.taken;
        if servers.len() > room {
            self.tell(Event::Left(servers.len() - room));
        }
        for (name, value) in servers.into_iter().take(room) {
            if self.tx.is_closed() {
                return;
            }
            self.taken += 1;
            let same = |(n, v): &(String, Value)| *n == name && *v == value;
            if let Some(at) = self.seen.iter().position(same) {
                self.tell(Event::Also(at, place.clone()));
                continue;
            }
            self.tell(Event::Server(server(
                &name,
                &value,
                place.clone(),
                &self.paths,
            )));
            self.seen.push((name, value));
        }
    }
}

/// Whether a project's folder was deleted. One that cannot be looked at was
/// not: reading its file then says so.
fn gone(folder: &str) -> bool {
    match std::fs::metadata(folder) {
        Ok(meta) => !meta.is_dir(),
        Err(e) => e.kind() == ErrorKind::NotFound,
    }
}

fn opened<T: Default>(read: Result<T, FileState>) -> (T, FileState) {
    match read {
        Ok(value) => (value, FileState::Read),
        Err(state) => (T::default(), state),
    }
}

fn server(name: &str, value: &Value, place: Place, paths: &Paths) -> FoundServer {
    let (built, skipped) = match entry::build(value, paths) {
        Ok(built) => (built, None),
        Err(why) => (entry::Built::default(), Some(why.to_string())),
    };
    FoundServer {
        name: withhold::server_name(name).into(),
        places: vec![place],
        entry: built.entry,
        target: built.target,
        needs: built.needs,
        left_out: built.left_out,
        notes: built.notes,
        skipped,
    }
}
