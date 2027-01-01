//! Which listening programs are servers to show, whose they are, and whether
//! one can be stopped on its own.
//!
//! **Whose.** A command of this worker carries its chat in
//! `III_STARTED_FROM_SESSION`, an agent's process or its shell in
//! `III_SESSION_ID`. Whatever they start inherits it, also after the command
//! that started it has ended.
//!
//! **The agent's own process** has to be found, because it and its helper
//! programs are no servers of the chat. Two kinds of agents put the variable in
//! two places: an ACP agent (`acp-client`) has it itself, Claude Code gives it
//! only to the shells it opens. So the search goes up from the server as long
//! as the value stays the same, and looks at who is above: an iii worker means
//! that the last one was the agent; anybody else is the agent. With nobody
//! above, the command has ended and its server was left behind: no agent.
//!
//! **An environment that can't be read** says nothing. macOS hides those of its
//! own programs (`/bin/zsh`, `/usr/bin/make`), and agents run commands through
//! them, so the search goes on past one.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::net::IpAddr;
use std::path::Path;

use iii_processes::{
    ForeignPort, ProcInfo, ProcTable, Scanner, SocketListener, daemon_namespace, environ_vars,
    group_key, is_engine, is_running, leads_terminal, process_group, same_user, session,
    start_token,
};

use super::{Server, StartedBy};
use crate::exec::policy::{AGENT_SESSION_KEY, STARTED_FROM_KEY};
use crate::jobs::still_stands_for;

const WORKER_KEY: &str = "III_WORKER_NAME";

/// Agents a person may start by hand, which then have no chat of their own in
/// their environment. The four the `tmux` worker knows by default.
const AGENTS: &[&str] = &["claude", "codex", "opencode", "gemini"];

const MAX_NAME_CHARS: usize = 60;

const WITH_III: &str =
    "It runs in one process group with a part of iii, so it can't be stopped on its own.";
const WITH_AGENT: &str =
    "It runs in one process group with an agent, so it can't be stopped on its own.";
const WITH_TERMINAL: &str =
    "It runs in one process group with its terminal, so it can't be stopped on its own.";
const OF_ANOTHER_USER: &str = "It runs as another user, so it can't be stopped from here.";
const NOT_READABLE: &str = "The system doesn't say which program has this port, often because it \
                            is another user's, so it can't be stopped from here.";
const NO_GROUP: &str = "Its process group can't be read, so it can't be stopped from here.";

/// What a process was started with, as far as it matters here.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Env {
    /// `III_STARTED_FROM_SESSION`
    pub started_from: Option<String>,
    /// `III_SESSION_ID`
    pub agent_session: Option<String>,
    /// `III_WORKER_NAME` is set.
    pub worker: bool,
}

impl Env {
    /// The chat the process was started from.
    fn chat(&self) -> Option<&str> {
        self.started_from
            .as_deref()
            .or(self.agent_session.as_deref())
    }
}

/// What is asked of the system about one process, when it is needed. A test
/// answers for a machine it made up.
pub(super) trait Machine {
    /// `None`: it can't be read, which is not "without the variables".
    fn env(&self, pid: u32) -> Option<Env>;
    fn group(&self, pid: u32) -> Option<u32>;
    fn group_key(&self, group: u32) -> Option<String>;
    fn session(&self, pid: u32) -> Option<u32>;
    fn leads_terminal(&self, pid: u32) -> bool;
    fn is_running(&self, pid: u32) -> bool;
    fn start_token(&self, pid: u32) -> Option<u64>;
    fn started_at_ms(&self, pid: u32) -> Option<u64>;
    fn same_user(&self, pid: u32) -> bool;
    fn is_file(&self, path: &Path) -> bool;
}

/// This machine, for one reading.
pub(super) struct Live<'a> {
    scanner: &'a Scanner,
    env: RefCell<HashMap<u32, Option<Env>>>,
}

impl<'a> Live<'a> {
    pub fn new(scanner: &'a Scanner) -> Self {
        Self {
            scanner,
            env: RefCell::new(HashMap::new()),
        }
    }
}

impl Machine for Live<'_> {
    fn env(&self, pid: u32) -> Option<Env> {
        self.env
            .borrow_mut()
            .entry(pid)
            .or_insert_with(|| {
                let mut vars =
                    environ_vars(pid, &[STARTED_FROM_KEY, AGENT_SESSION_KEY, WORKER_KEY])?;
                let mut take = |key| vars.remove(key).filter(|value| !value.trim().is_empty());
                Some(Env {
                    started_from: take(STARTED_FROM_KEY),
                    agent_session: take(AGENT_SESSION_KEY),
                    worker: take(WORKER_KEY).is_some(),
                })
            })
            .clone()
    }

    fn group(&self, pid: u32) -> Option<u32> {
        process_group(pid)
    }

    fn group_key(&self, group: u32) -> Option<String> {
        group_key(group)
    }

    fn session(&self, pid: u32) -> Option<u32> {
        session(pid)
    }

    fn leads_terminal(&self, pid: u32) -> bool {
        leads_terminal(pid)
    }

    fn is_running(&self, pid: u32) -> bool {
        is_running(pid)
    }

    fn start_token(&self, pid: u32) -> Option<u64> {
        start_token(pid)
    }

    fn started_at_ms(&self, pid: u32) -> Option<u64> {
        self.scanner.started_at_ms(pid)
    }

    fn same_user(&self, pid: u32) -> bool {
        same_user(pid)
    }

    fn is_file(&self, path: &Path) -> bool {
        path.is_file()
    }
}

/// A background job of this worker of which something runs.
#[derive(Debug, Clone)]
pub(super) struct JobRoot {
    /// It leads, or led, its own session and group.
    pub pid: u32,
    /// When it started, to tell it from a later process with its number.
    pub start: Option<u64>,
    pub id: String,
    pub session: Option<String>,
    /// A page started it for a person.
    pub for_a_person: bool,
}

/// A terminal of this worker whose program still runs.
#[derive(Debug, Clone)]
pub(super) struct TerminalRoot {
    pub pid: u32,
    pub session: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub(super) struct Roots {
    /// This worker's own process.
    pub worker: u32,
    pub jobs: Vec<JobRoot>,
    pub terminals: Vec<TerminalRoot>,
}

/// A server, with what stopping it needs.
#[derive(Debug, Clone)]
pub(super) struct Found {
    pub server: Server,
    pub pid: u32,
    pub start: u64,
    pub group: Option<u32>,
    pub strangers: Strangers,
}

/// What a server's group has that names another chat than its own, or none,
/// listening or not. One that names none may still be the chat's: a program can
/// start a helper with a short environment of its own.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Strangers {
    pub of_another_chat: bool,
    pub of_no_chat: bool,
    /// Its environment can't be read, and nothing else says whose it is. See
    /// [`Look::is_all_from`].
    pub unknown: bool,
}

/// Names a process and a port: its number, when it started, the port.
pub(super) fn server_id(pid: u32, start: u64, port: u16) -> String {
    format!("{pid}-{start}-{port}")
}

/// Every server to show, sorted by port.
pub(super) fn found(
    table: &ProcTable,
    listeners: &[SocketListener],
    foreign: &[ForeignPort],
    roots: &Roots,
    machine: &dyn Machine,
) -> Vec<Found> {
    // IPv4 and IPv6 of one program on one port are one server. So is a program
    // with helpers that got the port from it: the topmost one is the server. Not
    // so a helper in another group: a stop signals one group and leaves it running.
    let held: HashSet<(u16, u32)> = listeners.iter().map(|it| (it.port, it.pid)).collect();
    let mut sockets: BTreeMap<(u16, u32), Vec<&str>> = BTreeMap::new();
    for SocketListener {
        port, pid, address, ..
    } in listeners
    {
        let lineage = table.lineage(*pid);
        let group = machine.group(*pid);
        let topmost = lineage
            .iter()
            .rfind(|above| held.contains(&(*port, **above)) && machine.group(**above) == group);
        sockets
            .entry((*port, *topmost.unwrap_or(pid)))
            .or_default()
            .push(address);
    }
    let look = Look::new(table, roots, machine);
    let mut found: Vec<Found> = sockets
        .into_iter()
        .filter_map(|((port, pid), addresses)| look.server(port, pid, &addresses))
        .collect();
    say_what_ends_together(&mut found);
    found.extend(without_program(foreign));
    found.sort_by_key(|it| it.server.port);
    found
}

/// The ports of which nothing else can be read, one entry for each.
fn without_program(foreign: &[ForeignPort]) -> impl Iterator<Item = Found> {
    let mut ports: BTreeMap<u16, Vec<&str>> = BTreeMap::new();
    for ForeignPort { port, address } in foreign {
        ports.entry(*port).or_default().push(address);
    }
    ports.into_iter().map(|(port, addresses)| Found {
        server: Server {
            id: format!("port-{port}"),
            port,
            host: widest(&addresses),
            url: url(port),
            name: None,
            folder: None,
            started_at_ms: None,
            also_ends: Vec::new(),
            ask_first: false,
            session_id: None,
            from: None,
            job_id: None,
            group: None,
            can_stop: false,
            why_not: Some(NOT_READABLE.to_string()),
        },
        // Never read: it can't be stopped.
        pid: 0,
        start: 0,
        group: None,
        strangers: Strangers::default(),
    })
}

fn url(port: u16) -> String {
    format!("http://localhost:{port}")
}

/// A stop ends a whole process group, so each server says which others go with
/// it, and one that iii didn't start is asked about whichever is clicked. So is
/// whatever another chat has in the group.
fn say_what_ends_together(found: &mut [Found]) {
    let mut groups: HashMap<u32, (BTreeSet<u16>, bool)> = HashMap::new();
    for it in found.iter() {
        if let Some(group) = it.group {
            let (ports, from_no_chat) = groups.entry(group).or_default();
            ports.insert(it.server.port);
            *from_no_chat |= it.server.session_id.is_none();
        }
    }
    for it in found.iter_mut().filter(|it| it.server.can_stop) {
        let Found {
            server,
            group,
            strangers,
            ..
        } = it;
        if let Some((ports, from_no_chat)) = group.and_then(|group| groups.get(&group)) {
            let others = ports.iter().filter(|port| **port != server.port);
            server.also_ends = others.copied().collect();
            server.ask_first = *from_no_chat || strangers.of_another_chat;
        }
    }
}

struct Look<'a> {
    table: &'a ProcTable,
    roots: &'a Roots,
    machine: &'a dyn Machine,
    members: HashMap<u32, Vec<u32>>,
    /// This worker and everything above it.
    above_worker: HashSet<u32>,
}

impl<'a> Look<'a> {
    fn new(table: &'a ProcTable, roots: &'a Roots, machine: &'a dyn Machine) -> Self {
        let mut members: HashMap<u32, Vec<u32>> = HashMap::new();
        for proc in table.iter() {
            if let Some(group) = machine.group(proc.pid) {
                members.entry(group).or_default().push(proc.pid);
            }
        }
        Self {
            table,
            roots,
            machine,
            members,
            above_worker: table.lineage(roots.worker).into_iter().collect(),
        }
    }

    fn server(&self, port: u16, pid: u32, addresses: &[&str]) -> Option<Found> {
        let proc = self.table.get(pid)?;
        if self.is_never_shown(proc) {
            return None;
        }
        // Without it the process has just ended.
        let start = self.machine.start_token(pid)?;
        let group = self.machine.group(pid);
        let lineage = self.table.lineage(pid);
        let session_id = self.chat_of(&lineage);
        let job = self.roots.jobs.iter().find(|job| {
            (lineage.contains(&job.pid) || group == Some(job.pid)) && self.still_has(job)
        });
        let from = session_id.is_some().then(|| {
            if job.is_some_and(|job| job.for_a_person) {
                StartedBy::Script
            } else if self.is_in_terminal(pid, &lineage) {
                StartedBy::Terminal
            } else {
                StartedBy::Agent
            }
        });
        let why_not = if self.machine.same_user(pid) {
            self.why_not_alone(group, &lineage)
        } else {
            Some(OF_ANOTHER_USER)
        };
        let strangers = self.strangers(group, session_id.as_deref());
        let server = Server {
            id: server_id(pid, start, port),
            port,
            host: widest(addresses),
            url: url(port),
            name: Some(name(proc, self.machine)),
            folder: proc.cwd.clone().filter(|cwd| !cwd.is_empty()),
            started_at_ms: self.machine.started_at_ms(pid),
            // `say_what_ends_together`, once all are known.
            also_ends: Vec::new(),
            ask_first: false,
            session_id,
            from,
            job_id: job.map(|job| job.id.clone()),
            group: group.and_then(|group| self.machine.group_key(group)),
            can_stop: why_not.is_none(),
            why_not: why_not.map(str::to_string),
        };
        Some(Found {
            server,
            pid,
            start,
            group,
            strangers,
        })
    }

    /// What `group` has beside the programs of `chat`.
    fn strangers(&self, group: Option<u32>, chat: Option<&str>) -> Strangers {
        let members = group.and_then(|group| self.members.get(&group));
        let members = members.map(Vec::as_slice).unwrap_or(&[]);
        let mut found = Strangers::default();
        let mut unread = false;
        for pid in members {
            let Some(env) = self.machine.env(*pid) else {
                unread |= self.machine.is_running(*pid);
                continue;
            };
            match env.chat() {
                None => found.of_no_chat = true,
                Some(its) if chat.is_some_and(|chat| chat != its) => found.of_another_chat = true,
                Some(_) => {}
            }
        }
        found.unknown = unread && !chat.is_some_and(|chat| self.is_all_from(chat, members));
        found
    }

    /// Whether all `members` of a group were started from `chat`, also those whose
    /// environment can't be read.
    ///
    /// The system keeps a group within one session, and a process is in a session
    /// only when it was started in it, or began it. This worker starts each command
    /// in a session of its own
    /// ([`build_command`](crate::exec::host::build_command)) with the chat's mark.
    /// So that mark on the process that began the session, or a job of the chat that
    /// began it, speaks for all of them. The mark of another member doesn't: a
    /// program can write it for itself. Nor does an agent's `III_SESSION_ID`: its
    /// shells can run in the session of a terminal.
    fn is_all_from(&self, chat: &str, members: &[u32]) -> bool {
        members.iter().any(|pid| {
            let session = self.machine.session(*pid);
            let marked = |pid| {
                let env = self.machine.env(pid);
                env.is_some_and(|env| env.started_from.as_deref() == Some(chat))
            };
            session.is_some_and(marked)
                || self.roots.jobs.iter().any(|job| {
                    session == Some(job.pid)
                        && job.session.as_deref() == Some(chat)
                        && self.still_has(job)
                })
        })
    }

    /// iii's own processes, an agent's process with its helper programs, and
    /// the port through which a browser is driven.
    fn is_never_shown(&self, proc: &ProcInfo) -> bool {
        if proc.pid == self.roots.worker || self.is_iii(proc.pid) {
            return true;
        }
        if proc
            .argv
            .iter()
            .any(|arg| arg.starts_with("--remote-debugging-port"))
        {
            return true;
        }
        self.agent_above(proc.pid).is_some_and(|agent| {
            let group = self.machine.group(proc.pid);
            agent == proc.pid
                || proc.ppid == Some(agent)
                || (group.is_some() && group == self.machine.group(agent))
        })
    }

    /// The engine, a compose daemon or a worker.
    fn is_iii(&self, pid: u32) -> bool {
        self.table
            .get(pid)
            .is_some_and(|proc| daemon_namespace(proc).is_some() || is_engine(proc))
            || self.machine.env(pid).is_some_and(|env| env.worker)
    }

    /// The process of the agent `pid` was started by, or `pid` itself when it
    /// is one. See the module's text.
    fn agent_above(&self, pid: u32) -> Option<u32> {
        let env = self.machine.env(pid)?;
        // A command of this worker: its agent runs in no process of its own.
        if env.started_from.is_some() {
            return None;
        }
        let session = Some(env.agent_session?);
        let mut last = pid;
        for parent in self.table.lineage(pid).into_iter().skip(1) {
            if parent == self.roots.worker {
                return Some(last);
            }
            let proc = self.table.get(parent)?;
            if takes_orphans(proc) {
                return None;
            }
            match self.machine.env(parent) {
                None => last = parent,
                Some(env) if env.agent_session == session => last = parent,
                // One started by hand has no name in its environment.
                Some(env) if env.worker || proc.name == "acp-client" => return Some(last),
                Some(_) => return Some(parent),
            }
        }
        None
    }

    /// Whether the number of `job` still stands for it. The jobs were read before
    /// the processes, and one can have ended in between.
    fn still_has(&self, job: &JobRoot) -> bool {
        still_stands_for(job.start, self.machine.start_token(job.pid))
    }

    /// The chat a process with this `lineage` was started from: its own
    /// variable, or, when that can't be read, that of the nearest one above.
    /// What this worker started itself it knows without asking.
    fn chat_of(&self, lineage: &[u32]) -> Option<String> {
        for pid in lineage {
            if *pid == self.roots.worker {
                return None;
            }
            if let Some(env) = self.machine.env(*pid) {
                return env.chat().map(str::to_string);
            }
            let job = self.roots.jobs.iter().find(|job| job.pid == *pid);
            if let Some(job) = job.filter(|job| self.still_has(job)) {
                return job.session.clone();
            }
            let terminal = self.roots.terminals.iter().find(|it| it.pid == *pid);
            if let Some(terminal) = terminal {
                return terminal.session.clone();
            }
        }
        None
    }

    /// An agent's program, by its name.
    fn is_agent(&self, pid: u32) -> bool {
        self.table
            .get(pid)
            .is_some_and(|proc| proc.names().any(|name| AGENTS.contains(&name)))
    }

    fn is_in_terminal(&self, pid: u32, lineage: &[u32]) -> bool {
        let session = self.machine.session(pid);
        self.roots
            .terminals
            .iter()
            .any(|terminal| lineage.contains(&terminal.pid) || session == Some(terminal.pid))
    }

    /// Why a signal to `group`, the one of the server with this `lineage`, would
    /// reach something that has to stay.
    fn why_not_alone(&self, group: Option<u32>, lineage: &[u32]) -> Option<&'static str> {
        let Some(group) = group.filter(|group| *group > 1) else {
            return Some(NO_GROUP);
        };
        let members = self.members.get(&group).map(Vec::as_slice).unwrap_or(&[]);
        let any = |is: &dyn Fn(u32) -> bool| members.iter().any(|pid| is(*pid));
        if any(&|pid| self.above_worker.contains(&pid) || self.is_iii(pid)) {
            return Some(WITH_III);
        }
        if any(&|pid| {
            self.agent_above(pid)
                .is_some_and(|agent| members.contains(&agent))
        }) {
            return Some(WITH_AGENT);
        }
        // One started by hand: a script's `vite & claude` are one group. One
        // below the server is something the server uses itself.
        let is_below_it = |pid: u32| {
            let above = self.table.lineage(pid);
            above.iter().skip(1).any(|it| Some(it) == lineage.first())
        };
        if any(&|pid| self.is_agent(pid) && !is_below_it(pid)) {
            return Some(WITH_AGENT);
        }
        if any(&|pid| {
            self.roots.terminals.iter().any(|it| it.pid == pid) || self.machine.leads_terminal(pid)
        }) {
            return Some(WITH_TERMINAL);
        }
        None
    }
}

/// Whether `proc` gets the processes whose parent has ended: process 1, a
/// service manager or a container's first process, and iii itself where it is
/// one. None of them is an agent.
fn takes_orphans(proc: &ProcInfo) -> bool {
    const NAMES: &[&str] = &[
        "systemd",
        "init",
        "launchd",
        "tini",
        "dumb-init",
        "docker-init",
        "catatonit",
        "s6-svscan",
        "conmon",
    ];
    proc.pid <= 1
        || NAMES.contains(&proc.name.as_str())
        || proc.name.starts_with("containerd-shim")
        || daemon_namespace(proc).is_some()
        || is_engine(proc)
}

/// The address that lets the most machines in: the whole network, one of this
/// machine's addresses, this machine only.
fn widest(addresses: &[&str]) -> String {
    addresses
        .iter()
        .min_by_key(|address| match address.parse::<IpAddr>() {
            Ok(ip) if ip.is_unspecified() => 0,
            Ok(ip) if !ip.is_loopback() => 1,
            Ok(IpAddr::V4(_)) => 2,
            _ => 3,
        })
        .map(|address| address.to_string())
        .unwrap_or_default()
}

/// How much of a program's name Linux keeps.
const KERNEL_NAME_BYTES: usize = 15;

/// What a person calls the program: the script behind an interpreter, else the
/// program. An argument can be a password, so nothing else of the command line
/// is taken: the script only when it is the first argument and a file, and the
/// program from the name the system has for it. A program can write its own
/// title there, with arguments in it, so that ends where one could begin. Linux
/// cuts that name, and the path the program was started with has the rest.
fn name(proc: &ProcInfo, machine: &dyn Machine) -> String {
    let names: Vec<&str> = proc.names().collect();
    let interpreter = names.iter().take(2).find(|name| is_interpreter(name));
    if interpreter.is_some()
        && let Some(script) = proc.argv.get(1).filter(|arg| !arg.starts_with('-'))
        && let Some(file) = names.get(2)
        && machine.is_file(&Path::new(proc.cwd.as_deref().unwrap_or("/")).join(script))
    {
        return shortened(file);
    }
    let whole = names.get(1).filter(|file| {
        proc.name.len() == KERNEL_NAME_BYTES
            && file.starts_with(&proc.name)
            && !proc.argv0().contains(char::is_whitespace)
    });
    let program = interpreter.or(whole).copied().unwrap_or(&proc.name);
    let end = [" -", "(", ":", "="]
        .iter()
        .filter_map(|mark| program.find(mark))
        .min()
        .unwrap_or(program.len());
    match shortened(&program[..end]) {
        name if name.is_empty() => "unknown program".to_string(),
        name => name,
    }
}

fn is_interpreter(name: &str) -> bool {
    // `python3.12` is `python`.
    let name = name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    matches!(
        name,
        "node"
            | "nodejs"
            | "bun"
            | "deno"
            | "python"
            | "ruby"
            | "perl"
            | "php"
            | "sh"
            | "bash"
            | "zsh"
            | "dash"
    )
}

fn shortened(name: &str) -> String {
    let name: String = name
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_NAME_CHARS)
        .collect();
    name.trim().to_string()
}

#[cfg(test)]
mod tests;
