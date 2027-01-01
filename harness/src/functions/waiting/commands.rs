//! The commands other workers run for a chat: the shell's jobs for iii's own agent, a
//! harness's background list for its agent, and which of them are servers.

use std::collections::{BTreeMap, BTreeSet};

use futures_util::future::join_all;
use iii_sdk::protocol::{CallRequest, CallRequestWithMetadata};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::heard::{background_changes, hear_servers, listen, own_subagents};
use super::{End, Entry, Kind, Part, State, observer_entry_id, tells};
use crate::bindings::Binding;
use crate::clients::engine::resolve_namespace;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::harnesses::{BACKGROUND_SUFFIXES, III, TURN_SUFFIX};

const JOB_FINISHED: &str = "shell::on-job-finished";
const SESSION_JOBS: &str = "shell::background::list";
const SERVERS: &str = "shell::servers::list";
const STATUS_CHANGED: &str = "session::on-status-changed";

/// Reading is for a screen that waits: a worker this slow is not asked longer.
const READ_TIMEOUT_MS: u64 = 5_000;

/// A row of `shell::background::list`. It has the command line too, which is never read
/// here: one can hold a password.
#[derive(Debug, Deserialize)]
struct Job {
    /// This run's: the job's own id, with when it started if the agent chose that id.
    id: String,
    /// The job's own. Absent from a shell that doesn't say it.
    #[serde(default)]
    job_id: Option<String>,
    session_id: String,
    state: String,
    #[serde(default)]
    description: Option<String>,
    /// Absent from a shell that doesn't say it, as its group.
    #[serde(default)]
    program: Option<String>,
    started_at_ms: i64,
    /// Its process group, as `shell::servers::list` names it.
    #[serde(default)]
    group: Option<String>,
}

/// The job's id as its agent, an observer of its end and `shell::servers::list` have it, cut
/// out of its run's: for a shell that doesn't say it.
pub(crate) fn job_id(run: &str, started_at_ms: i64) -> &str {
    let chosen = run.strip_suffix(&*started_at_ms.to_string());
    chosen.and_then(|id| id.strip_suffix('@')).unwrap_or(run)
}

fn is_live(state: &str) -> bool {
    matches!(state, "running" | "stopping")
}

impl Job {
    fn job_id(&self) -> &str {
        let cut = || job_id(&self.id, self.started_at_ms);
        self.job_id.as_deref().unwrap_or_else(cut)
    }

    /// Whether `server` is this job, and ends with it. What the job started in another
    /// process group is a server of its own.
    fn is(&self, server: &Server) -> bool {
        server.job_id.as_deref() == Some(self.job_id())
            && (self.group.is_none() || self.group == server.group)
    }
}

/// A row of a harness's `background::list` (chat-harnesses H26).
#[derive(Debug, Deserialize)]
struct Background {
    id: String,
    kind: String,
    state: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    subagent_session_id: Option<String>,
    started_at_ms: i64,
    #[serde(default)]
    deadline_ms: Option<i64>,
    #[serde(default)]
    stop_error: Option<String>,
    /// Its process groups, as `shell::servers::list` names them.
    #[serde(default)]
    groups: Vec<String>,
}

impl Background {
    fn is_live(&self) -> bool {
        is_live(&self.state)
    }
}

/// A row of `shell::servers::list`.
#[derive(Debug, Deserialize)]
struct Server {
    id: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    job_id: Option<String>,
    #[serde(default)]
    group: Option<String>,
    can_stop: bool,
    #[serde(default)]
    ask_first: bool,
    /// The chat it was started from.
    #[serde(default)]
    session_id: Option<String>,
    #[serde(default)]
    started_at_ms: Option<i64>,
}

/// What the other workers run for a chat.
#[derive(Default)]
pub(super) struct Running {
    /// Each with the namespace of its shell, `None` for this harness's own.
    jobs: Vec<(Option<String>, Job)>,
    background: Vec<(String, Background)>,
    servers: Vec<Server>,
    /// Whether the servers were read, so that a command can be told from one.
    told_apart: bool,
    /// The sub-agents that nothing else names any more.
    ended: Vec<String>,
    /// What could not be read. What is there is true all the same.
    pub unread: Vec<(Part, HarnessError)>,
}

impl Running {
    /// `ended`: sub-agents that nothing else names any more. What they left running
    /// goes on in this chat's name. `shown`: a client shows the list.
    pub async fn read(deps: &Deps, session_id: &str, ended: Vec<&str>, shown: bool) -> Self {
        let sessions: Vec<&str> = std::iter::once(session_id)
            .chain(ended.iter().copied())
            .collect();
        let reading = deps.ears.reading(session_id);
        let (shells, background, servers) = tokio::join!(
            shell_jobs(deps, &sessions),
            background_of(deps, session_id),
            servers(deps)
        );
        let mut running = Self {
            told_apart: servers.is_ok(),
            ended: ended.into_iter().map(str::to_string).collect(),
            ..Self::default()
        };
        for (namespace, jobs) in shells {
            let jobs = running.keep(Part::Commands, jobs);
            let jobs = jobs.into_iter().map(|job| (namespace.clone(), job));
            running.jobs.extend(jobs);
        }
        running.background = running.keep(Part::Commands, background);
        let ids = running.jobs.iter().map(|(_, job)| job.job_id().to_string());
        reading.found(ids.collect(), !running.background.is_empty());
        running.servers = running.keep(Part::Servers, servers);
        if shown {
            let servers_change =
                running.may_have_a_server_later() || running.outlived(session_id).next().is_some();
            hear_servers(deps, session_id, servers_change);
        }
        running
    }

    /// Their entries. A job whose end the agent observes takes its observer out of
    /// `observers`; `children` are the sub-agents listed already.
    pub fn entries(
        self,
        session_id: &str,
        bindings: &[Binding],
        children: &[Entry],
        observers: &mut Vec<Entry>,
    ) -> Vec<Entry> {
        let awaited = awaited_jobs(session_id, bindings);
        let outlived = self.outlived(session_id).map(|s| outlived(session_id, s));
        let outlived: Vec<Entry> = outlived.collect();
        let mut entries = jobs(session_id, self.jobs, &self.servers, &awaited, observers);
        // A command nobody can tell from a server is not said to be waited for.
        let commands = background(self.background, &self.servers, self.told_apart, children);
        entries.extend(commands);
        if !self.told_apart {
            // Any of them can be a server, with something in its group iii did not start.
            for entry in &mut entries {
                entry.ask_first = true;
            }
        }
        entries.extend(outlived);
        entries
    }

    /// The chat's servers whose command has ended, was no job (started with `&`, say), or
    /// runs in another process group and so ends without them.
    fn outlived(&self, session_id: &str) -> impl Iterator<Item = &Server> {
        let is_command = |server: &Server| {
            let mut own = self.jobs.iter().filter(|(shell, _)| shell.is_none());
            let live = self.background.iter().filter(|(_, item)| item.is_live());
            let mut groups = live.flat_map(|(_, item)| &item.groups);
            own.any(|(_, job)| job.is(server))
                || (server.group.is_some() && groups.any(|g| Some(g) == server.group.as_ref()))
        };
        self.servers.iter().filter(move |server| {
            let from = server.session_id.as_deref();
            from.is_some_and(|from| from == session_id || self.ended.iter().any(|id| id == from))
                && !is_command(server)
        })
    }

    /// Whether a command runs that is no server, and the shell can tell when it is one.
    fn may_have_a_server_later(&self) -> bool {
        let is_job = |job: &Job| self.servers.iter().any(|server| job.is(server));
        let is_background = |item: &Background| {
            let mut groups = self.servers.iter().filter_map(|s| s.group.as_ref());
            groups.any(|group| item.groups.contains(group))
        };
        let runs = |item: &Background| item.kind != "monitor" && item.state == "running";
        // Another shell's servers are not read.
        let mut own = self.jobs.iter().filter(|(shell, _)| shell.is_none());
        let mut background = self.background.iter().filter(|(_, item)| runs(item));
        self.told_apart
            && (own.any(|(_, job)| !is_job(job)) || background.any(|(_, i)| !is_background(i)))
    }

    fn keep<T>(&mut self, part: Part, read: Result<Vec<T>, HarnessError>) -> Vec<T> {
        read.unwrap_or_else(|error| {
            self.unread.push((part, error));
            Vec::new()
        })
    }
}

/// The background jobs of iii's own agent, by shell: a job started with `namespace`
/// runs under that namespace's shell. Without one that can name them, nobody can say.
async fn shell_jobs(
    deps: &Deps,
    sessions: &[&str],
) -> Vec<(Option<String>, Result<Vec<Job>, HarnessError>)> {
    if deps.function_known_absent(SESSION_JOBS).await {
        let error = "no shell worker that names a chat's commands";
        return vec![(None, Err(HarnessError::Dependency(error.into())))];
    }
    let own = resolve_namespace(SESSION_JOBS, None);
    let shells: BTreeSet<Option<String>> = deps
        .functions()
        .await
        .functions
        .iter()
        .filter(|f| f.function_id == "shell::exec_bg")
        .map(|f| Some(f.namespace.clone()).filter(|namespace| *namespace != own))
        .collect();
    if shells.is_empty() {
        // Neither known absent nor there: the functions have not been read yet.
        let error = "which shell workers there are is not known";
        return vec![(None, Err(HarnessError::Dependency(error.into())))];
    }
    for shell in &shells {
        listen(deps, shell.clone(), JOB_FINISHED.into(), None);
    }
    let read = |namespace: Option<String>| async move {
        let payload = json!({ "session_ids": sessions });
        let answer = ask(
            deps,
            namespace.clone(),
            SESSION_JOBS,
            payload,
            READ_TIMEOUT_MS,
        )
        .await;
        let jobs = answer.and_then(|answer| rows::<Job>(answer, "jobs"));
        // It also has those that ended a while ago.
        let live = |jobs: Vec<Job>| jobs.into_iter().filter(|job| is_live(&job.state)).collect();
        (namespace, jobs.map(live))
    };
    join_all(shells.into_iter().map(read)).await
}

/// The commands another harness's agent runs, each with its harness.
async fn background_of(
    deps: &Deps,
    session_id: &str,
) -> Result<Vec<(String, Background)>, HarnessError> {
    let stored = deps.session().await.stored(session_id).await?;
    let harness = stored.and_then(|session| session.harness);
    let Some(harness) = harness.filter(|harness| !harness.is_empty() && harness != III) else {
        return Ok(Vec::new());
    };
    // Its agent can start a sub-agent at any time, and only the session says so.
    listen(deps, None, STATUS_CHANGED.into(), Some(own_subagents()));
    let function_id = format!("{harness}{}", BACKGROUND_SUFFIXES[0]);
    if deps.function_known_absent(&function_id).await {
        // Without a turn function its worker is gone, and nobody can say.
        let turn = format!("{harness}{TURN_SUFFIX}");
        return if deps.function_known_absent(&turn).await {
            Err(HarnessError::Dependency(format!(
                "{harness} is not connected"
            )))
        } else {
            Ok(Vec::new())
        };
    }
    let on_changed = format!("{harness}{}", BACKGROUND_SUFFIXES[3]);
    listen(deps, None, on_changed, Some(background_changes()));
    let payload = json!({ "session_id": session_id });
    let answer = ask(deps, None, &function_id, payload, READ_TIMEOUT_MS).await?;
    let items = rows(answer, "items")?;
    Ok(items.into_iter().map(|i| (harness.clone(), i)).collect())
}

/// The programs that listen on a port, of every chat.
async fn servers(deps: &Deps) -> Result<Vec<Server>, HarnessError> {
    if deps.function_known_absent(SERVERS).await {
        let error = "no shell worker that names servers";
        return Err(HarnessError::Dependency(error.into()));
    }
    let answer = ask(deps, None, SERVERS, json!({}), READ_TIMEOUT_MS).await?;
    if answer["supported"] == false {
        let error = "the ports of this machine can't be read";
        return Err(HarnessError::Dependency(error.into()));
    }
    rows(answer, "servers")
}

/// A job runs along until something observes its end; then it takes the observer's
/// place, because that is what the agent waits for.
fn jobs(
    session_id: &str,
    jobs: Vec<(Option<String>, Job)>,
    servers: &[Server],
    awaited: &BTreeMap<(Option<String>, String), String>,
    observers: &mut Vec<Entry>,
) -> Vec<Entry> {
    let mut entry = |(namespace, job): (Option<String>, Job)| {
        // The servers are those of the harness's own shell. An agent chooses its jobs'
        // ids, so another shell's job can have the same one.
        let is_its = |server: &&Server| namespace.is_none() && job.is(server);
        let server = servers.iter().find(is_its);
        let id = match &namespace {
            Some(namespace) => format!("command:{namespace}/{}", job.id),
            None => format!("command:{}", job.id),
        };
        let observer = awaited.get(&(namespace.clone(), job.job_id().to_string()));
        let observer = observer.and_then(|id| {
            let at = observers.iter().position(|observer| observer.id == *id)?;
            Some(observers.remove(at))
        });
        let kind = if server.is_some() {
            Kind::Server
        } else {
            Kind::Command
        };
        // A server's own Stop looks first at what else ends with it.
        let end = match server {
            Some(server) if server.can_stop => End::Server(server.id.clone()),
            _ => End::Job {
                namespace,
                session_id: job.session_id.clone(),
                id: job.id.clone(),
            },
        };
        let stands_for = observer.as_ref().map(|o| o.id.clone());
        let job_id = Some(job.job_id().to_string());
        let words = |words: Option<String>| words.filter(|words| !words.trim().is_empty());
        let state = observer.as_ref().map_or(State::Running, |o| o.state);
        Entry {
            until_ms: observer.as_ref().and_then(|o| o.until_ms),
            title: observer
                .and_then(|o| o.title)
                .or(words(job.description))
                .or_else(|| server.and_then(|server| server.name.clone()))
                .or(words(job.program)),
            since_ms: Some(job.started_at_ms),
            session_id: Some(job.session_id).filter(|owner| owner != session_id),
            observer: stands_for,
            job_id,
            server_id: server.map(|server| server.id.clone()),
            ask_first: server.is_some_and(|server| server.ask_first),
            ..Entry::new(id, kind, state, Some(end))
        }
    };
    jobs.into_iter().map(&mut entry).collect()
}

/// A server that runs on without a command that is listed: nobody waits for it.
fn outlived(session_id: &str, server: &Server) -> Entry {
    let end = server.can_stop.then(|| End::Server(server.id.clone()));
    Entry {
        title: server.name.clone(),
        since_ms: server.started_at_ms,
        session_id: server
            .session_id
            .clone()
            .filter(|owner| owner != session_id),
        server_id: Some(server.id.clone()),
        ask_first: server.ask_first,
        ..Entry::new(
            format!("server:{}", server.id),
            Kind::Server,
            State::Running,
            end,
        )
    }
}

/// Another harness wakes its agent when a command ends, so that is waited for; a
/// server and a monitor go on until they are stopped.
fn background(
    items: Vec<(String, Background)>,
    servers: &[Server],
    told_apart: bool,
    children: &[Entry],
) -> Vec<Entry> {
    let own = |(_, item): &(String, Background)| {
        // A sub-agent that is listed names its own.
        let child = item.subagent_session_id.as_ref();
        let listed =
            child.is_some_and(|id| children.iter().any(|c| c.session_id.as_ref() == Some(id)));
        item.is_live() && !listed
    };
    let entry = |(harness, item): (String, Background)| {
        let is_its = |server: &&Server| {
            server
                .group
                .as_ref()
                .is_some_and(|g| item.groups.contains(g))
        };
        let server = servers.iter().find(is_its);
        let (kind, state) = match (&*item.kind, server) {
            (_, Some(_)) => (Kind::Server, State::Running),
            ("monitor", None) => (Kind::Monitor, State::Running),
            _ if told_apart => (Kind::Command, State::Waiting),
            _ => (Kind::Command, State::Running),
        };
        let id = format!("command:{}", item.id);
        let end = End::Background {
            harness,
            id: item.id,
        };
        Entry {
            title: item
                .description
                .filter(|words| !words.trim().is_empty())
                .or_else(|| server.and_then(|server| server.name.clone())),
            since_ms: Some(item.started_at_ms),
            until_ms: item.deadline_ms,
            stop_error: item.stop_error,
            server_id: server.map(|server| server.id.clone()),
            ask_first: server.is_some_and(|server| server.ask_first),
            ..Entry::new(id, kind, state, Some(end))
        }
    };
    items.into_iter().filter(own).map(entry).collect()
}

/// Calls another worker. Its refusal is the error, in its words.
pub(super) async fn ask(
    deps: &Deps,
    namespace: Option<String>,
    function_id: &str,
    payload: Value,
    timeout_ms: u64,
) -> Result<Value, HarnessError> {
    let request: CallRequestWithMetadata = CallRequest {
        function_id: function_id.to_string(),
        payload,
        action: None,
        timeout_ms: Some(timeout_ms),
    }
    .into();
    let request = match namespace {
        Some(namespace) => request.namespace(namespace),
        None => request,
    };
    let answer = deps.iii.call(request).await;
    answer.map_err(|error| HarnessError::Dependency(format!("{function_id}: {error}")))
}

fn rows<T: DeserializeOwned>(mut answer: Value, key: &str) -> Result<Vec<T>, HarnessError> {
    let rows = answer.get_mut(key).map(Value::take).unwrap_or_default();
    serde_json::from_value(rows)
        .map_err(|error| HarnessError::Dependency(format!("malformed {key}: {error}")))
}

/// The jobs whose end the agent observes, each with its observer's entry. A job is named
/// by its shell's namespace too, `None` for the harness's own.
fn awaited_jobs(
    session_id: &str,
    bindings: &[Binding],
) -> BTreeMap<(Option<String>, String), String> {
    let own = resolve_namespace(SESSION_JOBS, None);
    let job = |b: &Binding| {
        let source = b
            .source
            .as_ref()
            .filter(|s| s.function_id == JOB_FINISHED)?;
        let job_id = source.args.as_ref()?["job_id"].as_str()?;
        let namespace = source.namespace.clone().filter(|shell| *shell != own);
        Some(((namespace, job_id.to_string()), observer_entry_id(b)))
    };
    let telling = bindings.iter().filter(|b| tells(b, session_id));
    telling.filter_map(job).collect()
}

#[cfg(test)]
mod tests {
    use super::super::tests::{NOW, child, observer, states};
    use super::super::{observers, subagents};
    use super::*;

    fn server(change: Value) -> Server {
        let mut server = json!({ "id": "42-1:5173", "name": "vite", "can_stop": true });
        server
            .as_object_mut()
            .unwrap()
            .extend(change.as_object().unwrap().clone());
        serde_json::from_value(server).unwrap()
    }

    // Prevents: a command said to be waited for that nobody waits for, and one that is
    // waited for listed twice, as itself and as its observer.
    #[test]
    fn a_job_is_waited_for_when_its_end_is_observed() {
        let on_end = |id: &str, job: &str| {
            observer(id, |b| {
                b["source"] = json!({ "function_id": JOB_FINISHED, "args": { "job_id": job } });
                b["dedup_key"] = json!({ "action": format!("{job} is done") });
            })
        };
        let bindings = [on_end("o1", "tests"), on_end("o2", "ended")];
        let mut observers = observers("s", &bindings, NOW);
        let job = |id: &str| Job {
            id: format!("{id}@{NOW}"),
            job_id: None,
            session_id: if id == "build" { "ended" } else { "s" }.into(),
            state: "running".into(),
            description: (id == "theirs").then(|| "Dev server".into()),
            program: Some("npm".into()),
            started_at_ms: NOW,
            group: None,
        };
        let mut running = Vec::from(["tests", "dev", "theirs", "build"].map(|id| (None, job(id))));
        // Not the server: that is another shell's job by the same id.
        running.push((Some("other".to_string()), job("dev")));
        let servers = [
            server(json!({ "job_id": "dev" })),
            server(json!({ "job_id": "theirs", "ask_first": true })),
        ];

        let awaited = awaited_jobs("s", &bindings);
        let entries = jobs("s", running, &servers, &awaited, &mut observers);

        let named = states(&entries);
        let named: Vec<_> = named
            .iter()
            .map(|(id, state)| (id.strip_suffix(&*format!("@{NOW}")).unwrap(), *state))
            .collect();
        assert_eq!(
            named,
            [
                ("command:tests", State::Waiting),
                ("command:dev", State::Running),
                ("command:theirs", State::Running),
                ("command:build", State::Running),
                ("command:other/dev", State::Running)
            ]
        );
        let titles: Vec<_> = entries
            .iter()
            .map(|e| e.title.as_deref().unwrap())
            .collect();
        assert_eq!(
            titles,
            ["tests is done", "vite", "Dev server", "npm", "npm"]
        );
        assert_eq!(entries[1].kind, Kind::Server);
        assert_eq!(entries[4].kind, Kind::Command);
        // Left running by a sub-agent that has ended.
        assert_eq!(entries[3].session_id.as_deref(), Some("ended"));
        assert_eq!(entries[1].session_id, None);
        assert_eq!(entries[1].end, Some(End::Server("42-1:5173".into())));
        // iii did not start all that ends with this one: no way round the question.
        let asks: Vec<bool> = entries.iter().map(|e| e.ask_first).collect();
        assert_eq!(asks, [false, false, true, false, false]);
        assert_eq!(states(&observers), [("observer:o2", State::Waiting)]);
    }

    // Prevents: a dev server that seems to keep the agent waiting for good, and a
    // sub-agent's command listed beside the sub-agent that runs it.
    #[test]
    fn another_harnesss_command_is_waited_for_unless_it_goes_on() {
        let item = |id: &str, kind: &str, state: &str, more: Value| {
            let mut item = json!({
                "id": id, "kind": kind, "state": state, "started_at_ms": NOW,
                "command": "npm test --token=s3cret",
            });
            let more = more.as_object().unwrap().clone();
            item.as_object_mut().unwrap().extend(more);
            let item: Background = serde_json::from_value(item).unwrap();
            ("claude-code".to_string(), item)
        };
        let items = vec![
            item(
                "b1",
                "shell",
                "running",
                json!({ "description": "Run the tests" }),
            ),
            item("b2", "shell", "running", json!({ "groups": ["42-1"] })),
            item("b3", "monitor", "stopping", json!({})),
            item("b4", "shell", "exited", json!({})),
            item(
                "b5",
                "shell",
                "running",
                json!({ "subagent_session_id": "a" }),
            ),
            item(
                "b6",
                "shell",
                "running",
                json!({ "subagent_session_id": "gone" }),
            ),
        ];
        let children = subagents("s", &[], &[child("a", "working")]);

        let servers = [server(json!({ "group": "42-1" }))];
        let entries = background(items, &servers, true, &children);

        assert_eq!(
            states(&entries),
            [
                ("command:b1", State::Waiting),
                ("command:b2", State::Running),
                ("command:b3", State::Running),
                ("command:b6", State::Waiting)
            ]
        );
        let titles: Vec<_> = entries.iter().map(|e| e.title.as_deref()).collect();
        assert_eq!(titles, [Some("Run the tests"), Some("vite"), None, None]);
        assert_eq!(entries[1].server_id.as_deref(), Some("42-1:5173"));
        assert!(!serde_json::to_string(&entries).unwrap().contains("s3cret"));
    }

    // Prevents: a job said to be waited for, by the words of an observer that is on another
    // shell's job of the same id.
    #[test]
    fn an_observer_is_on_the_job_of_its_shell() {
        let on_other = observer("o", |b| {
            b["source"] = json!({ "function_id": JOB_FINISHED, "namespace": "other",
                "args": { "job_id": "tests" } });
        });
        let job = |namespace: Option<&str>| {
            let job = json!({ "id": "tests", "session_id": "s", "state": "running",
                "command": "npm test", "started_at_ms": NOW });
            let job = serde_json::from_value(job).unwrap();
            (namespace.map(str::to_string), job)
        };
        let running = Running {
            jobs: vec![job(None), job(Some("other"))],
            ..Default::default()
        };
        let mut observers = observers("s", std::slice::from_ref(&on_other), NOW);

        let entries = running.entries("s", &[on_other], &[], &mut observers);

        assert_eq!(
            states(&entries),
            [
                ("command:tests", State::Running),
                ("command:other/tests", State::Waiting)
            ]
        );
        assert!(observers.is_empty());
    }

    // Prevents: a Stop on a command that ends only what it started in a process group of its
    // own, and that one left running with nothing that shows it.
    #[test]
    fn what_a_job_started_in_another_group_is_a_server_of_its_own() {
        let of = |id: &str, group: &str| {
            server(json!({ "id": id, "job_id": "dev", "session_id": "s", "group": group }))
        };
        let job = json!({ "id": "dev", "session_id": "s", "state": "running", "program": "npm",
            "command": "npm run dev", "started_at_ms": NOW, "group": "50-1" });
        let running = |servers| Running {
            jobs: vec![(None, serde_json::from_value(job.clone()).unwrap())],
            servers,
            ..Default::default()
        };
        let ends = |servers| {
            let entries = running(servers).entries("s", &[], &[], &mut Vec::new());
            let end = |entry: Entry| (entry.id, entry.end.unwrap());
            entries.into_iter().map(end).collect::<Vec<_>>()
        };
        let by_itself = ("server:helper".into(), End::Server("helper".into()));

        assert_eq!(
            ends(vec![of("helper", "60-1"), of("main", "50-1")]),
            [
                ("command:dev".into(), End::Server("main".into())),
                by_itself.clone()
            ]
        );
        let job = End::Job {
            namespace: None,
            session_id: "s".into(),
            id: "dev".into(),
        };
        assert_eq!(
            ends(vec![of("helper", "60-1")]),
            [("command:dev".into(), job), by_itself]
        );
    }

    // Prevents: a server that runs on with nothing in the chat that shows or stops it, and
    // one of another chat, or one that is listed as its command, in the list.
    #[test]
    fn a_server_that_outlives_its_command_is_listed_by_itself() {
        let item = |id: &str, state: &str, group: &str| {
            let item = json!({ "id": id, "kind": "shell", "state": state, "started_at_ms": NOW,
                "groups": [group] });
            let item = serde_json::from_value(item).unwrap();
            ("claude-code".to_string(), item)
        };
        let of = |chat: &str, group: &str| {
            let id = format!("{group}:3000");
            server(json!({ "id": id, "session_id": chat, "group": group }))
        };
        let running = Running {
            background: vec![item("b1", "exited", "7-1"), item("b2", "running", "8-1")],
            servers: vec![
                of("s", "7-1"),
                of("s", "8-1"),
                of("elsewhere", "9-1"),
                of("ended", "10-1"),
            ],
            told_apart: true,
            ended: vec!["ended".into()],
            ..Default::default()
        };

        let entries = running.entries("s", &[], &[], &mut Vec::new());

        assert_eq!(
            states(&entries),
            [
                ("command:b2", State::Running),
                ("server:7-1:3000", State::Running),
                ("server:10-1:3000", State::Running)
            ]
        );
        assert_eq!(entries[1].end, Some(End::Server("7-1:3000".into())));
        assert_eq!(entries[2].session_id.as_deref(), Some("ended"));
    }

    // Prevents: a dev server that keeps the chat "waiting" for good where the ports of the
    // machine can't be read, and one that is ended there without a word about what else ends.
    #[test]
    fn without_the_ports_a_command_only_runs_along_and_its_stop_asks() {
        let item = json!({ "id": "b1", "kind": "shell", "state": "running",
            "started_at_ms": NOW, "stop_error": "no process found" });
        let item: Background = serde_json::from_value(item).unwrap();
        let job = json!({ "id": "build", "session_id": "s", "state": "running",
            "command": "npm run build", "started_at_ms": NOW });
        let job: Job = serde_json::from_value(job).unwrap();
        let running = Running {
            jobs: vec![(None, job)],
            background: vec![("claude-code".into(), item)],
            unread: vec![(Part::Servers, HarnessError::Dependency("no ports".into()))],
            ..Default::default()
        };

        let entries = running.entries("s", &[], &[], &mut Vec::new());

        assert_eq!(
            states(&entries),
            [
                ("command:build", State::Running),
                ("command:b1", State::Running)
            ]
        );
        assert_eq!(entries[1].stop_error.as_deref(), Some("no process found"));
        assert!(entries.iter().all(|entry| entry.ask_first));
    }

    // Prevents: an observer that never finds the job it is on.
    #[test]
    fn a_run_is_told_from_the_job_its_agent_named() {
        assert_eq!(job_id("dev@1800", 1800), "dev");
        assert_eq!(job_id("dev@home", 1800), "dev@home");
        assert_eq!(job_id("dev@1800", 1801), "dev@1800");
        assert_eq!(job_id("5f1c", 1800), "5f1c");
        // What the shell says counts.
        let job = json!({ "id": "dev@1800", "job_id": "dev@1800", "session_id": "s",
            "state": "running", "started_at_ms": 1800 });
        let job: Job = serde_json::from_value(job).unwrap();
        assert_eq!(job.job_id(), "dev@1800");
    }

    // Prevents: an answer of another shape taken for "nothing runs", or a panic on it.
    #[test]
    fn a_malformed_answer_is_an_error() {
        for answer in [json!({}), json!("no"), json!([]), json!({ "jobs": {} })] {
            assert!(rows::<Job>(answer.clone(), "jobs").is_err(), "{answer}");
        }
        assert!(
            rows::<Job>(json!({ "jobs": [] }), "jobs")
                .unwrap()
                .is_empty()
        );
    }
}
