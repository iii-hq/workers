//! Claude Code and Codex running outside tmux, found by process.
//!
//! The collector's slow loop walks the process table with the same matchers
//! the panes use. An agent here is the top-level process with a matcher's
//! name: what runs under it (a shell, an MCP server, a sub-agent's own
//! `claude`) is not another row. Left out are what is already a pane's (the
//! collector knows those) and what iii itself started: the `claude` and
//! `codex` that the harness and the `claude-code` and `codex` workers launch
//! run under a process with `III_WORKER_NAME` in its environment, or under
//! an `iii:c:` compose daemon.

use std::collections::{HashMap, HashSet};

use crate::activity::{self, ClaudeRecord};
use crate::agents::AgentSet;
use crate::compose;
use crate::model::AgentState;
use crate::procs::{self, IiiEnv, ProcInfo, ProcTable};

/// One agent running outside tmux.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutsideAgent {
    pub pid: u32,
    /// Matcher id (`claude`, `codex`).
    pub agent_id: String,
    /// Display name (`Claude Code`).
    pub label: String,
    pub state: AgentState,
    /// Where it runs: Claude's own record of it, else the process's folder.
    pub cwd: Option<String>,
    /// Claude Code's session id, from `sessions/<pid>.json`.
    pub session_id: Option<String>,
}

/// What is read from the machine about one process: a seam, so a test feeds
/// a made-up process tree and a temporary folder of session files.
pub trait Look {
    /// What Claude Code process `pid` records about itself, and the state
    /// that says.
    fn claude(&self, pid: u32) -> Option<(ClaudeRecord, Option<AgentState>)>;
    /// Whether the process belongs to the user this worker runs as.
    fn mine(&self, pid: u32) -> bool;
}

/// The machine itself.
pub struct System;

impl Look for System {
    fn claude(&self, pid: u32) -> Option<(ClaudeRecord, Option<AgentState>)> {
        let dir = activity::claude_config_dir(pid)?;
        activity::claude_record_in(&dir, pid, procs::proc_start(pid), false)
    }

    fn mine(&self, pid: u32) -> bool {
        procs::owned_by_me(pid)
    }
}

/// The processes that are an agent outside the panes, before the iii ones
/// are taken away: top-level matcher processes none of the panes holds.
fn top_level<'a>(
    table: &'a ProcTable,
    agents: &AgentSet,
    panes: &HashSet<u32>,
) -> Vec<(usize, &'a ProcInfo)> {
    let mut out: Vec<(usize, &ProcInfo)> = table
        .iter()
        .filter_map(|proc| Some((agents.matcher_of(proc)?, proc)))
        .filter(|(_, proc)| {
            // Its ancestors: no pane, and no other agent above it.
            table.lineage(proc.pid).into_iter().skip(1).all(|above| {
                !panes.contains(&above)
                    && table
                        .get(above)
                        .is_none_or(|p| agents.matcher_of(p).is_none())
            }) && !panes.contains(&proc.pid)
        })
        .collect();
    out.sort_by_key(|(_, proc)| proc.pid);
    out
}

/// The pids whose environment [`find`] needs: each candidate and its
/// ancestors.
pub fn candidates(table: &ProcTable, agents: &AgentSet, panes: &HashSet<u32>) -> Vec<u32> {
    let mut pids: Vec<u32> = top_level(table, agents, panes)
        .into_iter()
        .flat_map(|(_, proc)| table.lineage(proc.pid))
        .collect();
    pids.sort_unstable();
    pids.dedup();
    pids
}

/// Whether iii started the process: it or an ancestor carries
/// `III_WORKER_NAME`, or is an `iii:c:` compose daemon.
fn started_by_iii(table: &ProcTable, env: &HashMap<u32, IiiEnv>, pid: u32) -> bool {
    table.lineage(pid).into_iter().any(|pid| {
        env.get(&pid).is_some_and(|env| env.worker.is_some())
            || table
                .get(pid)
                .is_some_and(|proc| compose::daemon_namespace(proc).is_some())
    })
}

/// Every agent running outside tmux, lowest pid first. `panes` are the
/// panes' own processes, `env` the iii environment of [`candidates`].
pub fn find(
    table: &ProcTable,
    agents: &AgentSet,
    panes: &HashSet<u32>,
    env: &HashMap<u32, IiiEnv>,
    look: &dyn Look,
) -> Vec<OutsideAgent> {
    top_level(table, agents, panes)
        .into_iter()
        .filter(|(_, proc)| !started_by_iii(table, env, proc.pid) && look.mine(proc.pid))
        .filter_map(|(index, proc)| {
            let agent = agents.get(index)?;
            let (record, state) = if agent.id == "claude" {
                look.claude(proc.pid).unzip()
            } else {
                (None, None)
            };
            let cwd = record
                .as_ref()
                .and_then(|record| record.cwd.clone())
                .filter(|cwd| !cwd.is_empty())
                .or_else(|| proc.cwd.clone());
            Some(OutsideAgent {
                pid: proc.pid,
                agent_id: agent.id.clone(),
                label: agent.label.clone(),
                // Without a session file (Codex has none to read) all that is
                // known is that it runs.
                state: state.flatten().unwrap_or(AgentState::Working),
                cwd,
                session_id: record.and_then(|record| record.session_id),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::default_agents;
    use std::path::{Path, PathBuf};

    fn proc(pid: u32, ppid: u32, name: &str, argv: &[&str], cwd: Option<&str>) -> ProcInfo {
        ProcInfo {
            pid,
            ppid: Some(ppid),
            name: name.to_string(),
            argv: argv.iter().map(|a| a.to_string()).collect(),
            cwd: cwd.map(str::to_string),
        }
    }

    fn agents() -> AgentSet {
        AgentSet::compile(&default_agents()).unwrap()
    }

    /// Session files in a temporary Claude Code folder.
    struct Files(PathBuf);

    impl Files {
        fn new() -> Self {
            let dir = std::env::temp_dir()
                .join(format!("tmux-outside-{}", uuid::Uuid::new_v4().simple()));
            std::fs::create_dir_all(dir.join("sessions")).unwrap();
            Self(dir)
        }

        fn session(&self, pid: u32, status: &str, cwd: &str) {
            let json = format!(
                r#"{{"pid":{pid},"sessionId":"s-{pid}","cwd":"{cwd}","status":"{status}"}}"#
            );
            std::fs::write(self.0.join("sessions").join(format!("{pid}.json")), json).unwrap();
        }
    }

    impl Drop for Files {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    impl Look for Files {
        fn claude(&self, pid: u32) -> Option<(ClaudeRecord, Option<AgentState>)> {
            let dir: &Path = &self.0;
            activity::claude_record_in(dir, pid, None, false)
        }

        fn mine(&self, _pid: u32) -> bool {
            true
        }
    }

    fn worker_env() -> IiiEnv {
        IiiEnv {
            worker: Some("harness".into()),
            engine_url: None,
        }
    }

    fn pids(found: &[OutsideAgent]) -> Vec<u32> {
        found.iter().map(|agent| agent.pid).collect()
    }

    #[test]
    fn descendants_of_a_pane_are_not_outside() {
        let table = ProcTable::from_procs([
            proc(1, 0, "init", &["init"], None),
            proc(10, 1, "zsh", &["zsh"], None),
            proc(11, 10, "claude", &["claude"], None),
            proc(20, 1, "kitty", &["kitty"], None),
            proc(21, 20, "claude", &["claude"], None),
        ]);
        let panes = HashSet::from([10]);
        let files = Files::new();
        let found = find(&table, &agents(), &panes, &HashMap::new(), &files);
        assert_eq!(pids(&found), vec![21]);
        // An agent that is the pane's own process is the pane's too.
        let panes = HashSet::from([21]);
        let found = find(&table, &agents(), &panes, &HashMap::new(), &files);
        assert_eq!(pids(&found), vec![11]);
    }

    #[test]
    fn what_iii_started_is_left_out() {
        let table = ProcTable::from_procs([
            proc(1, 0, "init", &["init"], None),
            // A worker (env III_WORKER_NAME) and the claude it runs.
            proc(30, 1, "node", &["node", "worker.js"], None),
            proc(31, 30, "claude", &["claude"], None),
            // A compose daemon and a claude two levels under it.
            proc(40, 1, "iii:c:default", &["iii:c:default"], None),
            proc(41, 40, "sh", &["sh", "-c", "x"], None),
            proc(42, 41, "codex", &["codex"], None),
            // Under no iii process.
            proc(50, 1, "codex", &["codex"], Some("/work/app")),
        ]);
        let env = HashMap::from([(30, worker_env())]);
        let found = find(&table, &agents(), &HashSet::new(), &env, &Files::new());
        assert_eq!(pids(&found), vec![50]);
        // The claude carrying the variable itself is iii's as well.
        let env = HashMap::from([(30, worker_env()), (50, worker_env())]);
        let found = find(&table, &agents(), &HashSet::new(), &env, &Files::new());
        assert!(found.is_empty());
    }

    #[test]
    fn only_the_top_level_process_is_a_row() {
        let table = ProcTable::from_procs([
            proc(1, 0, "init", &["init"], None),
            // `node …/codex.js` with the native codex under it, which has a
            // helper codex of its own, and a sub-agent claude under claude.
            proc(60, 1, "node", &["node", "/lib/codex.js"], Some("/w")),
            proc(61, 60, "codex", &["codex"], None),
            proc(62, 61, "codex", &["codex", "helper"], None),
            proc(70, 1, "claude", &["claude"], None),
            proc(71, 70, "zsh", &["zsh"], None),
            proc(72, 71, "claude", &["claude", "-p"], None),
        ]);
        let found = find(
            &table,
            &agents(),
            &HashSet::new(),
            &HashMap::new(),
            &Files::new(),
        );
        assert_eq!(pids(&found), vec![60, 70]);
        assert_eq!(found[0].agent_id, "codex");
        assert_eq!(found[0].state, AgentState::Working);
        assert_eq!(found[0].cwd.as_deref(), Some("/w"));
    }

    #[test]
    fn claude_state_and_folder_come_from_its_session_file() {
        let table = ProcTable::from_procs([
            proc(1, 0, "init", &["init"], None),
            proc(80, 1, "claude", &["claude"], Some("/proc/cwd")),
            proc(81, 1, "claude", &["claude"], None),
            proc(82, 1, "claude", &["claude"], None),
            proc(83, 1, "claude", &["claude"], Some("/fallback")),
        ]);
        let files = Files::new();
        files.session(80, "waiting", "/work/app");
        files.session(81, "busy", "/work/b");
        files.session(82, "idle", "/work/c");
        let found = find(&table, &agents(), &HashSet::new(), &HashMap::new(), &files);
        let by_pid = |pid| found.iter().find(|a| a.pid == pid).unwrap();
        assert_eq!(by_pid(80).state, AgentState::Waiting);
        assert_eq!(by_pid(80).cwd.as_deref(), Some("/work/app"));
        assert_eq!(by_pid(80).session_id.as_deref(), Some("s-80"));
        assert_eq!(by_pid(81).state, AgentState::Working);
        assert_eq!(by_pid(82).state, AgentState::Idle);
        // No session file: it runs, and the process's own folder is all there is.
        assert_eq!(by_pid(83).state, AgentState::Working);
        assert_eq!(by_pid(83).cwd.as_deref(), Some("/fallback"));
        assert_eq!(by_pid(83).session_id, None);
    }
}
