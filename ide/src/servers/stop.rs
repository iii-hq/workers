//! Stopping one server: this one, with what it started, and nothing else.
//!
//! The person's click and an agent's call come in through two functions. The
//! person may stop every server that can be stopped, one iii didn't start after
//! a question. An agent may stop what was started in its own chat, and which
//! chat that is the harness says, never the call's input nor another caller.
//!
//! The `id` a caller has can be old, so everything is read again, also who has
//! the port: a program that took over the process number has another id, and one
//! that got into a group with something that has to stay is refused.
//!
//! The whole process group is asked to end (SIGTERM). What still runs after
//! three seconds is ended, also one that was started in the meantime, as a server
//! does that replaces itself. But only as long as it is still that group: the
//! system may give the number to somebody else once it is empty ([`Group`]).
//!
//! What an agent's background job runs, or left running, is ended as by the Chat's
//! Stop ([`crate::background`]): by the job's own task, which holds the process and
//! knows that its number is still the job's. A job that a page started has nobody
//! who listens for a stop, so its group is signalled here. Either way the job's
//! record says who asked.

use std::time::Duration;

use iii_processes::{group_members, is_running, start_token};
use iii_sdk::errors::Error;
use iii_sdk::protocol::CallRequest;
use serde_json::{Value, json};

use super::rows::Strangers;
use super::{Found, Server, Servers, StopOwnRequest, StopRequest, StopResponse, StopState};
use crate::calling;
use crate::exec::error::ExecError;
use crate::jobs::{self, JobHandle, StoppedBy};

const LOOK_EVERY: Duration = Duration::from_millis(250);
/// How long it has to end by itself: 3 seconds.
const LOOKS: u32 = 12;
/// How long an ended process may take to be gone: a second.
const LOOKS_AFTER_KILL: u32 = 4;

/// What the engine is asked about who calls.
const WORKER_INFO_FN: &str = "engine::workers::info";
/// How long the engine may take to say who calls.
const ENGINE_TIMEOUT: Duration = Duration::from_secs(5);

/// Who wants a server stopped.
enum By {
    Person {
        /// They were asked about this one.
        asked: bool,
    },
    /// The agent of this chat.
    Chat(String),
}

impl Servers {
    /// `shell::servers::stop`. The harness refuses it to agents
    /// (`agent_call_forbidden`). An older one doesn't know it yet, but puts the
    /// folder, or the chat, on every call an agent makes. Nothing proves that a
    /// caller without either is a person: the README says what that means.
    pub async fn stop(&self, req: StopRequest) -> Result<StopResponse, ExecError> {
        if req.fs_scope.is_some() || calling::calling().is_some() {
            return Err(ExecError::new(
                "not_for_agents",
                "this is the person's control; shell::servers::stop-own stops a server that was \
                 started in your chat",
            ));
        }
        self.stop_for(&req.id, By::Person { asked: req.asked })
            .await
    }

    /// `shell::servers::stop-own`.
    pub async fn stop_own(&self, req: StopOwnRequest) -> Result<StopResponse, ExecError> {
        // Here, in the handler's own task: a spawned one has no invocation.
        let chat = calling::own_turn(|name| self.worker_info(name))
            .await
            .map_err(|error| caller_unknown(&error))?;
        let Some(chat) = chat else {
            return Err(ExecError::new(
                "no_chat",
                "this call is not one of a chat's own turn, so it has no servers of its own; the \
                 person can stop one in the console",
            ));
        };
        self.stop_for(&req.id, By::Chat(chat)).await
    }

    /// What the engine knows of the worker called `name` in this one's namespace.
    async fn worker_info(&self, name: String) -> Result<Value, Error> {
        let Some(iii) = &self.0.iii else {
            #[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
            return super::tests::worker_info(&name);
            #[cfg(not(all(test, any(target_os = "linux", target_os = "macos"))))]
            return Err(Error::Timeout);
        };
        let namespace = iii.namespace().unwrap_or_else(|| "default".to_string());
        let request = CallRequest {
            function_id: WORKER_INFO_FN.to_string(),
            payload: json!({ "name": name, "namespace": namespace }),
            action: None,
            timeout_ms: Some(ENGINE_TIMEOUT.as_millis() as u64),
        };
        // Also when the connection is down, and nothing is sent.
        tokio::time::timeout(ENGINE_TIMEOUT, iii.call(request))
            .await
            .unwrap_or(Err(Error::Timeout))
    }

    async fn stop_for(&self, id: &str, by: By) -> Result<StopResponse, ExecError> {
        let gone = Ok(StopResponse {
            state: StopState::Gone,
        });
        let _one_at_a_time = self.0.stopping.lock().await;
        let read = self
            .read_anew()
            .await
            .found
            .ok_or_else(|| ExecError::new("S216", "running servers can't be read here"))?;
        let Some(found) = read.iter().find(|found| found.server.id == id) else {
            return gone;
        };
        let server = &found.server;
        // The signal reaches the whole group, so these end with it.
        let together: Vec<&Server> = read
            .iter()
            .filter(|other| other.group == found.group)
            .map(|other| &other.server)
            .collect();
        if let By::Chat(chat) = &by
            && !together
                .iter()
                .all(|server| server.session_id.as_ref() == Some(chat))
        {
            return Err(ExecError::new(
                "not_this_chat",
                "this server, or one that ends with it, was not started in your chat, so only \
                 the person can stop it",
            ));
        }
        if let Some(why_not) = &server.why_not {
            return Err(ExecError::new("cannot_stop", why_not.as_str()));
        }
        // What doesn't listen ends with it as well.
        if matches!(by, By::Chat(_)) && found.strangers != Strangers::default() {
            return Err(ExecError::new(
                "not_this_chat",
                "a program in one process group with this server doesn't say that it was started \
                 in your chat, and would end with it, so only the person can stop it",
            ));
        }
        if server.ask_first && !matches!(by, By::Person { asked: true }) {
            return Err(ExecError::new(
                "ask_first",
                "iii didn't start this server, or one that ends with it, or something of another \
                 chat ends with it: ask the person, naming the program and its folder, then pass \
                 asked: true",
            ));
        }
        let by = match by {
            By::Person { .. } => StoppedBy::User,
            By::Chat(_) => StoppedBy::Agent,
        };
        let ended = end(found, by).await;
        // That reading still has it.
        self.0.reader.lock().await.last = None;
        let state = ended?;
        self.0.feed.expect_gone(&together).await;
        Ok(StopResponse { state })
    }
}

/// The engine didn't say who calls.
fn caller_unknown(error: &Error) -> ExecError {
    // This worker's connection may not ask, and that stays so.
    let what_to_do = if error.code() == Some("FORBIDDEN") {
        format!("the engine's listener for this worker has to expose {WORKER_INFO_FN}")
    } else {
        "try again".to_string()
    };
    ExecError::new(
        "caller_unknown",
        format!("the engine didn't say who calls, so nothing was stopped; {what_to_do}: {error}"),
    )
}

/// A process, told from a later one with its number. Without a start, macOS
/// doesn't let this worker read it: it counts for as long as it runs.
type Member = (u32, Option<u64>);

/// What a group's number stands for at one moment.
#[derive(Debug, Default)]
struct Look {
    /// The running processes in it.
    members: Vec<Member>,
    /// When the process with the group's own number started, `None` without one.
    first_start: Option<u64>,
}

impl Look {
    async fn at(group: u32) -> Self {
        // Linux has no list of a group's members: every process is looked at.
        tokio::task::spawn_blocking(move || Self {
            members: group_members(group)
                .into_iter()
                .map(|pid| (pid, start_token(pid)))
                // One that ended just now has no start either.
                .filter(|(pid, start)| start.is_some() || is_running(*pid))
                .collect(),
            // After them: if the number was given away in between, this shows it.
            first_start: start_token(group),
        })
        .await
        .unwrap_or_default()
    }

    /// Whether this is still the group that `before` saw, with somebody in it.
    ///
    /// Whoever is there beside one from before was started by the group itself.
    /// With all of those gone, it may be what they left behind on their way out, or
    /// another group with the same number. That one begins with a process that has
    /// this number, and no process gets it while the old group has anybody left. To
    /// go unseen it would have to come, start another and end between two looks.
    fn goes_on_from(&self, before: &Self) -> bool {
        self.members.iter().any(|it| before.members.contains(it))
            || (!self.members.is_empty()
                && (self.first_start.is_none() || self.first_start == before.first_start))
    }
}

/// A process group, followed from look to look.
struct Group {
    number: u32,
    last: Look,
}

impl Group {
    /// Whether anybody still runs in it.
    async fn still_runs(&mut self) -> bool {
        let mut now = Look::at(self.number).await;
        if now.members.is_empty() {
            // The processes are read one by one: one that started another and ended
            // meanwhile can hide both.
            now = Look::at(self.number).await;
        }
        let goes_on = now.goes_on_from(&self.last);
        if goes_on {
            self.last = now;
        }
        goes_on
    }

    /// Whether it is empty, looked at up to `looks` times. After a `false` the last
    /// look has just seen somebody.
    async fn has_ended(&mut self, looks: u32) -> bool {
        for _ in 0..looks {
            tokio::time::sleep(LOOK_EVERY).await;
            if !self.still_runs().await {
                return true;
            }
        }
        false
    }
}

async fn end(found: &Found, by: StoppedBy) -> Result<StopState, ExecError> {
    let number = found
        .group
        .ok_or_else(|| ExecError::new("S216", "its process group can't be read"))?;
    let mut group = Group {
        number,
        last: Look::at(number).await,
    };
    if !group.last.members.contains(&(found.pid, Some(found.start))) {
        return Ok(StopState::Gone);
    }
    // Held until it was asked to end, so that its record can say who did that.
    let mut job = match found.server.job_id.as_deref() {
        Some(id) => jobs::running_in_group(id, number).await,
        None => None,
    };
    if !job.as_deref_mut().is_some_and(|job| ask_its_task(job, by)) {
        // Finding its job took a moment.
        if !group.still_runs().await {
            return Ok(StopState::Stopped);
        }
        if signal(number, Signal::End)?
            && let Some(job) = &mut job
        {
            job.killed(Some(by));
        }
    }
    drop(job);
    if group.has_ended(LOOKS).await {
        return Ok(StopState::Stopped);
    }
    // Nothing comes between the last look and this.
    signal(number, Signal::Kill)?;
    if group.has_ended(LOOKS_AFTER_KILL).await {
        return Ok(StopState::Stopped);
    }
    Err(ExecError::new("S216", "it was ended, but still runs"))
}

/// Has the task of `job` end its group. `false`: the job has none that listens.
fn ask_its_task(job: &mut JobHandle, by: StoppedBy) -> bool {
    let Some(background) = &job.background else {
        return false;
    };
    // Somebody was first: a stop is on its way.
    if job.record.stopped_by.is_none() {
        background.ask_to_stop(&mut job.record, by);
    }
    true
}

#[derive(Clone, Copy)]
enum Signal {
    End,
    Kill,
}

/// Signals every process of `group`. `false`: it was empty.
#[cfg(unix)]
fn signal(group: u32, signal: Signal) -> Result<bool, ExecError> {
    let refused = |why: String| ExecError::new("S216", format!("it could not be stopped: {why}"));
    let group = libc::pid_t::try_from(group)
        .ok()
        // SAFETY: getpgrp has no preconditions and cannot fail.
        .filter(|group| *group > 1 && *group != unsafe { libc::getpgrp() })
        .ok_or_else(|| refused("not a group to signal".to_string()))?;
    let number = match signal {
        Signal::End => libc::SIGTERM,
        Signal::Kill => libc::SIGKILL,
    };
    // SAFETY: `group` is above 1 and not this worker's own, and has just been seen
    // to be the one that was read ([`Look::goes_on_from`]).
    if unsafe { libc::kill(-group, number) } == 0 {
        return Ok(true);
    }
    let error = std::io::Error::last_os_error();
    if error.raw_os_error() == Some(libc::ESRCH) {
        return Ok(false);
    }
    Err(refused(error.to_string()))
}

/// Ports can't be read here, so no server is ever found to stop.
#[cfg(not(unix))]
fn signal(_group: u32, _signal: Signal) -> Result<bool, ExecError> {
    Err(ExecError::new("S216", "it can't be stopped here"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_engine_forbids_is_not_to_be_tried_again() {
        let forbidden = caller_unknown(&Error::Remote {
            code: "FORBIDDEN".to_string(),
            message: "not allowed".to_string(),
            stacktrace: None,
        });
        assert!(
            forbidden
                .message
                .contains("has to expose engine::workers::info")
        );
        assert!(!forbidden.message.contains("try again"));
        let late = caller_unknown(&Error::Timeout);
        assert!(late.message.contains("try again"));
        assert_eq!(
            (forbidden.code, late.code),
            ("caller_unknown", "caller_unknown")
        );
    }

    #[test]
    fn a_group_goes_on_until_it_is_empty_or_its_number_is_somebody_elses() {
        let look = |members: &[(u32, u64)], first_start| Look {
            members: members.iter().map(|(pid, at)| (*pid, Some(*at))).collect(),
            first_start,
        };
        let before = look(&[(300, 1), (301, 2)], Some(1));
        // One from before is there, whoever else is.
        assert!(look(&[(301, 2), (302, 9)], None).goes_on_from(&before));
        // Only what they started: the first one has ended, or waits for its parent.
        assert!(look(&[(302, 9)], None).goes_on_from(&before));
        assert!(look(&[(302, 9)], Some(1)).goes_on_from(&before));
        assert!(!look(&[], None).goes_on_from(&before));
        assert!(!look(&[], Some(1)).goes_on_from(&before));
        // The number was given away: to a new group's first process, also when only
        // what that one started is still in the group.
        assert!(!look(&[(300, 9)], Some(9)).goes_on_from(&before));
        assert!(!look(&[(302, 10)], Some(9)).goes_on_from(&before));
        // The first one had ended before the first look.
        let before = look(&[(301, 2)], None);
        assert!(look(&[(302, 9)], None).goes_on_from(&before));
        assert!(!look(&[(300, 9)], Some(9)).goes_on_from(&before));
        // One that can't be read is there for as long as it runs.
        let unread = |first_start| Look {
            members: vec![(301, None)],
            first_start,
        };
        assert!(unread(None).goes_on_from(&unread(Some(1))));
        assert!(!look(&[], None).goes_on_from(&unread(Some(1))));
    }
}
