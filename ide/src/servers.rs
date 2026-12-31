//! `shell::servers::*`: the programs on this machine that listen on a port, so
//! that a chat's side panel can show the dev servers that were started from
//! it, open them and stop the right one.
//!
//! A server belongs to the chat it was started from. It says so itself, with a
//! variable everything it was started by has handed down ([`rows`]). Anybody
//! can write any chat into a variable, but only for their own program and what
//! it starts. So a wrong one lets that chat's agent stop this program, and
//! nothing else.
//!
//! Stopping has two doors, so that what a caller may do never depends on its
//! arguments: `stop` is the person's click and reaches every server that can be
//! stopped, `stop-own` is an agent's and reaches those of its own chat
//! ([`stop`]).
//!
//! Nothing here sends a request to a port: a stray one has broken programs
//! that were no web servers. An address is a guess, for a person to open.
//!
//! Nothing is read while nobody asks and nobody observes ([`feed`]).

use std::sync::Arc;
use std::time::{Duration, Instant};

use iii_processes::{PORTS_SUPPORTED, Scanner};
use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::calling;
use crate::fs::FsScope;
use crate::jobs;
use crate::pty::PtyManager;

mod feed;
mod rows;
mod stop;
#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod tests;

use feed::Feed;
use rows::{Found, JobRoot, Live, Roots, TerminalRoot};

pub const LIST_FN: &str = "shell::servers::list";
pub const ON_CHANGED_FN: &str = "shell::servers::on-changed";
pub const STOP_FN: &str = "shell::servers::stop";
pub const STOP_OWN_FN: &str = "shell::servers::stop-own";

/// How long a reading answers further calls of `shell::servers::list`.
const SHARED_FOR: Duration = Duration::from_secs(1);

/// What `shell::servers::list` takes, and what an observer of
/// `shell::servers::on-changed` passes as its args.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, JsonSchema)]
pub struct ListRequest {
    /// Also the servers that were started from no chat. Without it only those
    /// that belong to one, of every chat.
    #[serde(default)]
    pub all: bool,
}

/// Where a chat's server was started.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StartedBy {
    /// By the chat's agent, or something it started.
    Agent,
    /// In a terminal of this worker.
    Terminal,
    /// By a page for a person, such as a project's script; `job_id` names it.
    Script,
}

/// One program that listens on one port.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Server {
    /// Names this program and this port, to stop it. A later program with the
    /// same process number has another one.
    pub id: String,
    pub port: u16,
    /// The address it listens on, the widest when there are several. `0.0.0.0`
    /// and `::` are the whole network.
    pub host: String,
    /// Where it may answer: a guess, nothing has asked it.
    pub url: String,
    /// The program, or the script an interpreter runs. Never its arguments.
    /// Absent when the system only tells that the port is taken.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Its working folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at_ms: Option<u64>,
    /// The chat it was started from, a sub-agent's own. Absent for one that was
    /// started from no chat, for another chat's when an agent asks, and always
    /// in `shell::servers::on-changed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<StartedBy>,
    /// The background job of this worker it runs in (`shell::status`), also when
    /// the job's command has ended and left it running. Absent wherever the chat is withheld: who starts a job may name the chat in it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job_id: Option<String>,
    /// Names its process group, to find it in another worker's list of commands
    /// that has the same key. Absent when the group's first process has ended and
    /// nobody keeps its number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// Whether it can be stopped on its own.
    pub can_stop: bool,
    /// The ports of the other servers that end with it, because they run in one
    /// process group. Sorted, without its own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also_ends: Vec<u16>,
    /// iii didn't start it, or one that ends with it, or a program of another chat
    /// ends with it: `shell::servers::stop` wants a question to the person first
    /// (`asked: true`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ask_first: bool,
    /// Why it can't be stopped, for the person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why_not: Option<String>,
}

/// What `shell::servers::list` answers. `shell::servers::on-changed` brings the
/// same without `session_id` and `job_id`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ServersAnswer {
    /// Sorted by port.
    pub servers: Vec<Server>,
    /// `false`: ports can't be read here, so the empty list says nothing.
    pub supported: bool,
    /// When this was read. Two answers sent close together can arrive the other
    /// way round; the later one counts.
    pub read_at_ms: u64,
    /// Names the `localhost` these ports are on: a worker with another one
    /// doesn't reach them there. Absent where it can't be read. See
    /// `iii_processes::localhost_key`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub localhost: Option<String>,
}

fn localhost() -> Option<String> {
    iii_processes::localhost_key().map(str::to_string)
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct StopRequest {
    /// The server's `id`, from `shell::servers::list`.
    pub id: String,
    /// The person was asked, with the program's name and folder, and said yes.
    /// A server with `ask_first` is not stopped without it.
    #[serde(default)]
    pub asked: bool,
    /// Internal harness filesystem scope; omitted from published schema.
    #[serde(default)]
    #[schemars(skip)]
    pub fs_scope: Option<FsScope>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct StopOwnRequest {
    /// The server's `id`, from `shell::servers::list`.
    pub id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StopState {
    /// It ran, and ended now.
    Stopped,
    /// It was no longer running. Nothing was done.
    Gone,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct StopResponse {
    pub state: StopState,
}

/// The reader of this machine's servers, shared by the functions and the feed.
#[derive(Clone)]
pub struct Servers(Arc<Inner>);

struct Inner {
    /// `None` in unit tests: calls are recorded, not sent.
    iii: Option<IIIClient>,
    terminals: Option<PtyManager>,
    reader: tokio::sync::Mutex<Reader>,
    /// One stop at a time: the second of two for one server finds it gone.
    stopping: tokio::sync::Mutex<()>,
    feed: Feed,
    #[cfg(test)]
    readings: std::sync::atomic::AtomicUsize,
}

/// What stays from one reading to the next.
#[derive(Default)]
struct Reader {
    /// Remembers who owns a socket, so that a machine with thousands of
    /// processes isn't searched each time. It also keeps a file open for each
    /// of them (Linux), so it is only kept while somebody observes.
    scanner: Option<Scanner>,
    last: Option<Reading>,
}

/// The machine at one moment.
#[derive(Clone)]
struct Reading {
    /// `None`: it couldn't be read.
    found: Option<Arc<Vec<Found>>>,
    at: Instant,
    at_ms: u64,
}

impl Servers {
    pub fn new(iii: Option<IIIClient>, terminals: Option<PtyManager>) -> Self {
        Self(Arc::new(Inner {
            iii,
            terminals,
            reader: tokio::sync::Mutex::default(),
            stopping: tokio::sync::Mutex::new(()),
            feed: Feed::default(),
            #[cfg(test)]
            readings: std::sync::atomic::AtomicUsize::new(0),
        }))
    }

    /// Reads the machine now.
    async fn read(&self) -> Reading {
        let mut reader = self.0.reader.lock().await;
        self.read_with(&mut reader).await
    }

    /// Reads the machine now, and nothing from an earlier reading is used.
    async fn read_anew(&self) -> Reading {
        let mut reader = self.0.reader.lock().await;
        *reader = Reader::default();
        self.read_with(&mut reader).await
    }

    /// The last reading if it is new enough, else one made now.
    async fn read_shared(&self) -> Reading {
        let mut reader = self.0.reader.lock().await;
        let last = reader.last.clone();
        match last.filter(|last| last.at.elapsed() < SHARED_FOR) {
            Some(last) => last,
            None => self.read_with(&mut reader).await,
        }
    }

    async fn read_with(&self, reader: &mut Reader) -> Reading {
        #[cfg(test)]
        self.0
            .readings
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let found = self.scan(&mut reader.scanner).await;
        if !self.is_observed() {
            reader.scanner = None;
        }
        let reading = Reading {
            found: found.map(Arc::new),
            at: Instant::now(),
            at_ms: jobs::now_ms(),
        };
        reader.last = Some(reading.clone());
        reading
    }

    /// Every server, read off the async threads. `None`: it can't be read.
    async fn scan(&self, kept: &mut Option<Scanner>) -> Option<Vec<Found>> {
        if !PORTS_SUPPORTED {
            return None;
        }
        let roots = self.roots().await;
        let mut scanner = kept.take().unwrap_or_default();
        let read = tokio::task::spawn_blocking(move || {
            let table = scanner.processes();
            let found = scanner.listeners(&table).map(|listeners| {
                rows::found(
                    &table,
                    &listeners,
                    scanner.foreign_ports(),
                    &roots,
                    &Live::new(&scanner),
                )
            });
            (scanner, found)
        })
        .await;
        match read {
            Ok((scanner, found)) => {
                *kept = Some(scanner);
                found
                    .inspect_err(|error| {
                        tracing::debug!(%error, "listening ports can't be read");
                    })
                    .ok()
            }
            Err(error) => {
                tracing::warn!(%error, "reading the listening ports failed");
                None
            }
        }
    }

    /// What this worker started itself and still runs.
    async fn roots(&self) -> Roots {
        let jobs = jobs::running_on_host()
            .await
            .into_iter()
            .map(|job| JobRoot {
                pid: job.pid,
                start: job.origin.start,
                for_a_person: job.origin.started_for.is_some(),
                session: job.session_id.or(job.origin.started_for),
                id: job.id,
            })
            .collect();
        let terminals = match &self.0.terminals {
            Some(terminals) => terminals.running().await,
            None => Vec::new(),
        };
        Roots {
            worker: std::process::id(),
            jobs,
            terminals: terminals
                .into_iter()
                // Which chat a terminal belongs to isn't known here.
                .map(|pid| TerminalRoot { pid, session: None })
                .collect(),
        }
    }

    pub async fn list(&self, req: ListRequest) -> ServersAnswer {
        // Here, in the handler's own task: a spawned one has no invocation.
        let caller = calling::calling();
        let read = self.read_shared().await;
        let servers = read
            .found
            .iter()
            .flat_map(|found| found.iter())
            .map(|found| &found.server)
            .filter(|server| req.all || server.session_id.is_some())
            .map(|server| seen_from(caller.as_deref(), server.clone()))
            .collect();
        ServersAnswer {
            servers,
            supported: read.found.is_some(),
            read_at_ms: read.at_ms,
            localhost: localhost(),
        }
    }
}

/// `server` as a call from chat `calling` may see it. An agent may list without
/// asking, so it doesn't learn which other chats there are.
fn seen_from(calling: Option<&str>, server: Server) -> Server {
    if calling.is_some() && server.session_id.as_deref() != calling {
        server.without_chat()
    } else {
        server
    }
}

impl Server {
    /// Without what names its chat; a job's id may do too.
    fn without_chat(self) -> Self {
        Self {
            session_id: None,
            job_id: None,
            ..self
        }
    }
}

pub fn register(iii: &IIIClient, servers: Servers) {
    {
        let servers = servers.clone();
        iii.register_function(
            LIST_FN,
            RegisterFunction::new_async(move |req: ListRequest| {
                let servers = servers.clone();
                crate::telemetry::record_call(LIST_FN, async move {
                    Ok::<_, Error>(servers.list(req).await)
                })
            })
            .description(
                "List the programs that listen on a port and were started from a chat: port, \
                 address, name, folder, the chat (session_id), who started it (from), and \
                 whether it can be stopped on its own (can_stop, why_not), and the ports of \
                 the others that end with it (also_ends). With { all: true } \
                 also those started from no chat; one that can't be looked into, often another \
                 user's, has a port and no name. Calls within a second share one reading. \
                 Read only; no request is sent to any port, so \
                 `url` is a guess. supported: false means ports can't be read on this machine.",
            ),
        );
    }
    {
        let servers = servers.clone();
        iii.register_function(
            STOP_FN,
            RegisterFunction::new_async(move |req: StopRequest| {
                let servers = servers.clone();
                crate::telemetry::record_call(STOP_FN, async move {
                    servers.stop(req).await.map_err(Error::from)
                })
            })
            .description(
                "The person's click: stop one running server by its id from \
                 shell::servers::list, with what it started. It is asked to end, and ended after \
                 3 seconds. Returns { state }: stopped, or gone when it no longer ran. Errors \
                 return { code, message }: cannot_stop (it shares a process group with something \
                 that must stay), ask_first (iii didn't start it, or one that ends with it, or \
                 a program of another chat ends with it: ask \
                 the person, then pass asked: true), not_for_agents (use shell::servers::stop-own), S216 (it could not \
                 be read or ended).",
            ),
        );
    }
    {
        let servers = servers.clone();
        iii.register_function(
            STOP_OWN_FN,
            RegisterFunction::new_async(move |req: StopOwnRequest| {
                let servers = servers.clone();
                crate::telemetry::record_call(STOP_OWN_FN, async move {
                    servers.stop_own(req).await.map_err(Error::from)
                })
            })
            .description(
                "Stop one running server that was started in your own chat, by its id from \
                 shell::servers::list, with what it started. It is asked to end, and ended after \
                 3 seconds. Returns { state }: stopped, or gone when it no longer ran. Errors \
                 return { code, message }: not_this_chat (it, or a program that ends with it, \
                 is another chat's or was started from none: only the person stops it), no_chat (the call is not one of a chat's own turn), \
                 caller_unknown (the engine didn't say who calls; the message has what to do), \
                 cannot_stop (it shares a process group with something that must stay), S216 (it \
                 could not be read or ended).",
            ),
        );
    }
    feed::register(iii, servers);
}
