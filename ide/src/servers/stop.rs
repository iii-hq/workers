//! Stopping one server: this one, with what it started, and nothing else.
//!
//! The person's click and an agent's call come in through two functions. The
//! person may stop every server that can be stopped, one iii didn't start after
//! a question. An agent may stop what was started in its own chat, and which
//! chat that is the harness says, never the call's input.
//!
//! The `id` a caller has can be old, so everything is read again, also who has
//! the port: a program that took over the process number has another id, and one
//! that got into a group with something that has to stay is refused.
//!
//! The whole process group is asked to end (SIGTERM). What still runs after
//! three seconds is ended, but only while one of those that were asked is still
//! in the group: the system may give the number to somebody else once the group
//! is empty.
//!
//! A background job of this worker is ended by its own task as long as its
//! command runs: the task holds the process and knows that its number is still
//! the job's. What the command left behind is signalled here. Either way the
//! job's record says what happened, and who asked.

use std::time::Duration;

use iii_processes::{group_members, start_token};

use super::{Found, Server, Servers, StopOwnRequest, StopRequest, StopResponse, StopState};
use crate::calling;
use crate::exec::error::ExecError;
use crate::jobs;

const LOOK_EVERY: Duration = Duration::from_millis(250);
/// How long it has to end by itself: 3 seconds.
const LOOKS: u32 = 12;
/// How long an ended process may take to be gone: a second.
const LOOKS_AFTER_KILL: u32 = 4;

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
    /// folder, or the chat, on every call an agent makes.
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
        let Some(chat) = calling::own_turn() else {
            return Err(ExecError::new(
                "no_chat",
                "this call is not one of a chat's own turn, so it has no servers of its own; the \
                 person can stop one in the console",
            ));
        };
        self.stop_for(&req.id, By::Chat(chat)).await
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
        if server.ask_first && !matches!(by, By::Person { asked: true }) {
            return Err(ExecError::new(
                "ask_first",
                "iii didn't start this server, or one that ends with it: ask the person, naming \
                 the program and its folder, then pass asked: true",
            ));
        }
        let ended = end(found, matches!(by, By::Person { .. })).await;
        // That reading still has it.
        self.0.reader.lock().await.last = None;
        let state = ended?;
        self.0.feed.expect_gone(&together).await;
        Ok(StopResponse { state })
    }
}

/// A process, told from a later one with its number.
type Member = (u32, u64);

async fn members(group: u32) -> Vec<Member> {
    // Linux has no list of a group's members: every process is looked at.
    tokio::task::spawn_blocking(move || {
        group_members(group)
            .into_iter()
            .filter_map(|pid| Some((pid, start_token(pid)?)))
            .collect()
    })
    .await
    .unwrap_or_default()
}

/// Whether all of `first` have left `group`, looked at up to `looks` times.
async fn have_ended(group: u32, first: &[Member], looks: u32) -> bool {
    for _ in 0..looks {
        tokio::time::sleep(LOOK_EVERY).await;
        if !members(group).await.iter().any(|it| first.contains(it)) {
            return true;
        }
    }
    false
}

async fn end(found: &Found, by_person: bool) -> Result<StopState, ExecError> {
    let group = found
        .group
        .ok_or_else(|| ExecError::new("S216", "its process group can't be read"))?;
    let first = members(group).await;
    if !first.contains(&(found.pid, found.start)) {
        return Ok(StopState::Gone);
    }
    let by_its_job = match &found.server.job_id {
        Some(job_id) => jobs::request_end(job_id, group, by_person).await,
        None => false,
    };
    if !by_its_job {
        // Asking its job took a moment.
        if !members(group).await.iter().any(|it| first.contains(it)) {
            return Ok(StopState::Stopped);
        }
        signal(group, Signal::End)?;
    }
    if have_ended(group, &first, LOOKS).await {
        return Ok(StopState::Stopped);
    }
    // The last look saw one of them.
    signal(group, Signal::Kill)?;
    if have_ended(group, &first, LOOKS_AFTER_KILL).await {
        return Ok(StopState::Stopped);
    }
    Err(ExecError::new("S216", "it was ended, but still runs"))
}

#[derive(Clone, Copy)]
enum Signal {
    End,
    Kill,
}

/// Signals every process of `group`. An empty group is no error.
#[cfg(unix)]
fn signal(group: u32, signal: Signal) -> Result<(), ExecError> {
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
    // SAFETY: `group` is above 1 and not this worker's own, and one of the
    // processes it was read with has just been seen in it.
    if unsafe { libc::kill(-group, number) } == 0 {
        return Ok(());
    }
    let error = std::io::Error::last_os_error();
    if error.raw_os_error() == Some(libc::ESRCH) {
        return Ok(());
    }
    Err(refused(error.to_string()))
}

/// Ports can't be read here, so no server is ever found to stop.
#[cfg(not(unix))]
fn signal(_group: u32, _signal: Signal) -> Result<(), ExecError> {
    Err(ExecError::new("S216", "it can't be stopped here"))
}
