//! The process table and the TCP listening sockets of this user's processes.
//!
//! The table comes from `sysinfo` (Linux and macOS alike). Listening sockets
//! come from `/proc/net/tcp{,6}` plus each process's fd links on Linux, and
//! from `lsof` on macOS. Both are snapshots: who uses them scans again when it
//! needs to.

use std::collections::{HashMap, HashSet, VecDeque};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

mod groups;
mod iii;
#[cfg(target_os = "linux")]
mod linux;
mod localhost;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(any(target_os = "macos", all(test, unix)))]
mod output;
mod parse;

pub use groups::{group_key, group_members, is_running, leads_terminal, process_group, session};
pub use iii::{daemon_namespace, engine_namespace, is_engine};
pub use localhost::localhost_key;
pub use parse::{NetEntry, parse_lsof, parse_proc_net_tcp, procargs2_env};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcInfo {
    pub pid: u32,
    pub ppid: Option<u32>,
    pub name: String,
    pub argv: Vec<String>,
    pub cwd: Option<String>,
}

impl ProcInfo {
    /// Names a process answers to: its name, and the basenames of argv[0]
    /// and argv[1] (an interpreter's script, e.g. `node …/codex.js`).
    pub fn names(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.name.as_str())
            .chain(self.argv.first().map(|arg| basename(arg)))
            .chain(self.argv.get(1).map(|arg| basename(arg)))
    }

    pub fn argv0(&self) -> &str {
        self.argv.first().map(String::as_str).unwrap_or(&self.name)
    }
}

fn basename(arg: &str) -> &str {
    let base = arg.rsplit('/').next().unwrap_or(arg);
    base.strip_suffix(".js")
        .or_else(|| base.strip_suffix(".mjs"))
        .unwrap_or(base)
}

#[derive(Debug, Clone, Default)]
pub struct ProcTable {
    procs: HashMap<u32, ProcInfo>,
    children: HashMap<u32, Vec<u32>>,
}

impl ProcTable {
    pub fn from_procs(procs: impl IntoIterator<Item = ProcInfo>) -> Self {
        let procs: HashMap<u32, ProcInfo> = procs.into_iter().map(|p| (p.pid, p)).collect();
        let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
        for proc in procs.values() {
            if let Some(ppid) = proc.ppid.filter(|ppid| *ppid != proc.pid) {
                children.entry(ppid).or_default().push(proc.pid);
            }
        }
        for list in children.values_mut() {
            list.sort_unstable();
        }
        Self { procs, children }
    }

    pub fn get(&self, pid: u32) -> Option<&ProcInfo> {
        self.procs.get(&pid)
    }

    pub fn children(&self, pid: u32) -> &[u32] {
        self.children.get(&pid).map(Vec::as_slice).unwrap_or(&[])
    }

    pub fn len(&self) -> usize {
        self.procs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.procs.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &ProcInfo> {
        self.procs.values()
    }

    /// `pid` and everything below it, breadth first (shallowest first), with depth.
    pub fn subtree(&self, pid: u32, max_depth: usize) -> Vec<(u32, usize)> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let mut queue = VecDeque::from([(pid, 0)]);
        while let Some((current, depth)) = queue.pop_front() {
            if !seen.insert(current) {
                continue;
            }
            out.push((current, depth));
            if depth < max_depth {
                queue.extend(
                    self.children(current)
                        .iter()
                        .map(|child| (*child, depth + 1)),
                );
            }
        }
        out
    }

    /// `pid` and its ancestors, nearest first.
    pub fn lineage(&self, pid: u32) -> Vec<u32> {
        let mut out = vec![pid];
        let mut current = pid;
        while let Some(parent) = self.get(current).and_then(|p| p.ppid) {
            if parent == 0 || out.contains(&parent) || out.len() > 128 {
                break;
            }
            out.push(parent);
            current = parent;
        }
        out
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AddressFamily {
    Ipv4,
    Ipv6,
}

/// A TCP socket in LISTEN state owned by `pid`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SocketListener {
    pub port: u16,
    pub address: String,
    pub family: AddressFamily,
    pub pid: u32,
}

/// A TCP socket in LISTEN state whose program can't be read: another user's, or
/// one that doesn't let itself be looked into.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForeignPort {
    pub port: u16,
    pub address: String,
}

/// The two environment variables that tie a process to iii.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IiiEnv {
    pub worker: Option<String>,
    pub engine_url: Option<String>,
}

pub struct Scanner {
    system: System,
    foreign: Vec<ForeignPort>,
    #[cfg(target_os = "linux")]
    inode_owners: linux::Owners,
}

impl Default for Scanner {
    fn default() -> Self {
        Self::new()
    }
}

impl Scanner {
    pub fn new() -> Self {
        Self {
            system: System::new(),
            foreign: Vec::new(),
            #[cfg(target_os = "linux")]
            inode_owners: linux::Owners::default(),
        }
    }

    /// Refresh and copy the process table. Threads are left out. Blocking.
    pub fn processes(&mut self) -> ProcTable {
        // sysinfo reads a process's name only when it first sees it, so a shell
        // that became a server (`exec ./server`) would stay a shell for good.
        self.system = System::new();
        self.system.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing()
                .without_tasks()
                .with_cmd(UpdateKind::Always)
                .with_cwd(UpdateKind::OnlyIfNotSet),
        );
        ProcTable::from_procs(
            self.system
                .processes()
                .values()
                .filter(|p| p.thread_kind().is_none())
                .map(|process| ProcInfo {
                    pid: process.pid().as_u32(),
                    ppid: process.parent().map(Pid::as_u32),
                    name: process.name().to_string_lossy().into_owned(),
                    argv: process
                        .cmd()
                        .iter()
                        .map(|arg| arg.to_string_lossy().into_owned())
                        .collect(),
                    cwd: process.cwd().map(|cwd| cwd.to_string_lossy().into_owned()),
                }),
        )
    }

    /// When `pid` started, in milliseconds since the epoch, to the second, as
    /// the last [`Scanner::processes`] read it. For showing;
    /// [`start_token`] tells two processes with one pid apart.
    pub fn started_at_ms(&self, pid: u32) -> Option<u64> {
        let process = self.system.process(Pid::from_u32(pid))?;
        Some(process.start_time().saturating_mul(1_000)).filter(|ms| *ms > 0)
    }

    /// `III_WORKER_NAME` / `III_URL` of the given processes (only those this
    /// user may read). Blocking.
    pub fn iii_env(&mut self, pids: &[u32]) -> HashMap<u32, IiiEnv> {
        if pids.is_empty() {
            return HashMap::new();
        }
        let wanted: Vec<Pid> = pids.iter().map(|pid| Pid::from_u32(*pid)).collect();
        self.system.refresh_processes_specifics(
            ProcessesToUpdate::Some(&wanted),
            false,
            ProcessRefreshKind::nothing()
                .without_tasks()
                .with_environ(UpdateKind::OnlyIfNotSet),
        );
        let mut out = HashMap::new();
        for pid in &wanted {
            let Some(process) = self.system.process(*pid) else {
                continue;
            };
            let mut env = IiiEnv::default();
            for entry in process.environ() {
                let entry = entry.to_string_lossy();
                if let Some(value) = entry.strip_prefix("III_WORKER_NAME=") {
                    env.worker = Some(value.to_string()).filter(|v| !v.is_empty());
                } else if let Some(value) = entry.strip_prefix("III_URL=") {
                    env.engine_url = Some(value.to_string()).filter(|v| !v.is_empty());
                }
            }
            if env != IiiEnv::default() {
                out.insert(pid.as_u32(), env);
            }
        }
        out
    }

    /// The ports whose program can't be read, as the last
    /// [`Scanner::listeners`] found them. Empty on macOS, which doesn't tell.
    pub fn foreign_ports(&self) -> &[ForeignPort] {
        &self.foreign
    }

    /// TCP listening sockets with their owning pid. Blocking.
    #[cfg(target_os = "linux")]
    pub fn listeners(&mut self, table: &ProcTable) -> Result<Vec<SocketListener>, String> {
        let (listeners, foreign) = linux::listeners(table, &mut self.inode_owners)?;
        self.foreign = foreign;
        Ok(listeners)
    }

    #[cfg(target_os = "macos")]
    pub fn listeners(&mut self, _table: &ProcTable) -> Result<Vec<SocketListener>, String> {
        macos::listeners()
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    pub fn listeners(&mut self, _table: &ProcTable) -> Result<Vec<SocketListener>, String> {
        Err("listening ports are not supported on this platform".to_string())
    }
}

pub const PORTS_SUPPORTED: bool = cfg!(any(target_os = "linux", target_os = "macos"));

/// Paths `pids` hold open that `keep` accepts (only this user's processes
/// are readable). Blocking.
#[cfg(target_os = "linux")]
pub fn open_files(
    pids: &[u32],
    keep: impl Fn(&std::path::Path) -> bool,
) -> Vec<std::path::PathBuf> {
    linux::open_files(pids, keep)
}

#[cfg(target_os = "macos")]
pub fn open_files(
    pids: &[u32],
    keep: impl Fn(&std::path::Path) -> bool,
) -> Vec<std::path::PathBuf> {
    macos::open_files(pids, keep)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn open_files(
    _pids: &[u32],
    _keep: impl Fn(&std::path::Path) -> bool,
) -> Vec<std::path::PathBuf> {
    Vec::new()
}

/// One environment variable of `pid`, as [`environ_vars`] reads it. Blocking.
pub fn environ_var(pid: u32, key: &str) -> Option<String> {
    environ_vars(pid, &[key])?.remove(key)
}

/// The variables named in `keys` that `pid` was started with, read now. Only
/// those are kept: an environment holds passwords, and nothing here logs one.
/// An empty map when it was started without any, `None` when this user may not
/// read it. macOS also hides the environment of the programs that come with it
/// (`/bin/sh`, `/bin/zsh`), which reads as `None` too, and so does an empty one
/// there. So does one that a program wrote its title over (nginx, postgres).
/// `None` never means "without the variable". Blocking.
pub fn environ_vars(pid: u32, keys: &[&str]) -> Option<HashMap<String, String>> {
    #[cfg(target_os = "linux")]
    {
        linux::environ(pid).and_then(|entries| pick(entries, keys))
    }
    #[cfg(target_os = "macos")]
    {
        macos::environ(pid).and_then(|entries| pick(entries, keys))
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = (pid, keys);
        None
    }
}

/// The first entry of each of `keys` among `KEY=value` entries; `None` when
/// there are entries and none is of that form: then it is no environment.
#[cfg(any(test, target_os = "linux", target_os = "macos"))]
fn pick(entries: Vec<String>, keys: &[&str]) -> Option<HashMap<String, String>> {
    if !entries.is_empty() && !entries.iter().any(|entry| entry.contains('=')) {
        return None;
    }
    let mut out = HashMap::new();
    for entry in entries {
        if let Some((key, value)) = entry.split_once('=')
            && keys.contains(&key)
        {
            out.entry(key.to_string())
                .or_insert_with(|| value.to_string());
        }
    }
    Some(out)
}

/// Whether `pid` runs as this worker's user, read now. Blocking.
pub fn same_user(pid: u32) -> bool {
    #[cfg(target_os = "linux")]
    {
        linux::same_user(pid)
    }
    #[cfg(target_os = "macos")]
    {
        macos::same_user(pid)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = pid;
        false
    }
}

/// The parent of `pid`, read now (`/proc/<pid>/stat` on Linux,
/// `proc_pidinfo` on macOS); elsewhere `None`. Blocking.
pub fn parent(pid: u32) -> Option<u32> {
    #[cfg(target_os = "linux")]
    {
        linux::parent(pid)
    }
    #[cfg(target_os = "macos")]
    {
        macos::parent(pid)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = pid;
        None
    }
}

/// Whether `pid` is `ancestor` or runs under it, read now. Blocking.
pub fn descends_from(pid: u32, ancestor: u32) -> bool {
    let mut current = pid;
    // A process tree is never this deep; a loop in a racing read ends here.
    for _ in 0..64 {
        if current == ancestor {
            return true;
        }
        match parent(current) {
            Some(next) if next != current && next > 0 => current = next,
            _ => return false,
        }
    }
    false
}

/// When `pid` started, as Claude Code records it in its session's
/// `procStart`, read now: Linux's clock ticks since boot (field 22 of
/// `/proc/<pid>/stat`), macOS's start second (Claude Code writes `ps -o
/// lstart=` in UTC there). Elsewhere `None`. Blocking.
pub fn proc_start(pid: u32) -> Option<ProcStart> {
    #[cfg(target_os = "linux")]
    {
        linux::start_ticks(pid).map(ProcStart::Ticks)
    }
    #[cfg(target_os = "macos")]
    {
        macos::start_second(pid).map(ProcStart::Second)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = pid;
        None
    }
}

/// A number that tells `pid` from a later process with the same pid: its start
/// as finely as the system keeps it. Only good for comparing. Elsewhere than on
/// Linux and macOS `None`. Blocking.
pub fn start_token(pid: u32) -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        linux::start_ticks(pid)
    }
    #[cfg(target_os = "macos")]
    {
        macos::start_micros(pid)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = pid;
        None
    }
}

/// When a process started, in the form its platform gives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcStart {
    /// Clock ticks since boot (Linux).
    Ticks(u64),
    /// Seconds since the epoch (macOS).
    Second(u64),
}

/// When `pid` started, in clock ticks since boot (field 22 of
/// `/proc/<pid>/stat`). Linux only; elsewhere `None`. Blocking.
pub fn start_ticks(pid: u32) -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        linux::start_ticks(pid)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = pid;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn proc(pid: u32, ppid: u32, name: &str, argv: &[&str]) -> ProcInfo {
        ProcInfo {
            pid,
            ppid: Some(ppid),
            name: name.to_string(),
            argv: argv.iter().map(|a| a.to_string()).collect(),
            cwd: None,
        }
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn parents_and_start_are_read_now() {
        let me = std::process::id();
        let parent = parent(me).expect("a parent");
        assert!(descends_from(me, me));
        assert!(descends_from(me, parent));
        assert!(!descends_from(parent, me));
        assert!(proc_start(me).is_some());
        assert_eq!(proc_start(me), proc_start(me));
    }

    #[test]
    fn subtree_is_breadth_first_with_depth() {
        let table = ProcTable::from_procs([
            proc(10, 1, "zsh", &["-zsh"]),
            proc(11, 10, "node", &["node", "/x/bin/codex.js"]),
            proc(12, 11, "codex", &["codex"]),
            proc(13, 10, "vim", &["vim"]),
        ]);
        assert_eq!(
            table.subtree(10, 8),
            vec![(10, 0), (11, 1), (13, 1), (12, 2)]
        );
        assert_eq!(table.subtree(10, 1), vec![(10, 0), (11, 1), (13, 1)]);
        assert_eq!(table.lineage(12), vec![12, 11, 10, 1]);
    }

    #[test]
    fn names_include_interpreter_scripts() {
        let p = proc(
            11,
            10,
            "node",
            &["node", "/usr/lib/node_modules/@openai/codex/bin/codex.js"],
        );
        assert_eq!(p.names().collect::<Vec<_>>(), vec!["node", "node", "codex"]);
    }

    #[test]
    fn only_the_asked_variables_are_kept() {
        let entries = ["A=1", "TOKEN=secret", "AB=2", "A=3", "B=x=y", "broken"]
            .map(str::to_string)
            .to_vec();
        assert_eq!(
            pick(entries, &["A", "B", "C"]),
            Some(HashMap::from([
                ("A".to_string(), "1".to_string()),
                ("B".to_string(), "x=y".to_string()),
            ]))
        );
        assert_eq!(pick(vec!["B=2".to_string()], &["A"]), Some(HashMap::new()));
    }

    #[test]
    fn a_title_written_over_the_environment_is_none() {
        let title = ["worker process", "", ""].map(str::to_string).to_vec();
        assert_eq!(pick(title, &["A"]), None);
        assert_eq!(pick(Vec::new(), &["A"]), Some(HashMap::new()));
    }

    /// `bash -lc 'cd web && exec ./server'`, first seen as the shell.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn a_program_that_took_a_shells_place_has_its_own_name_and_folder() {
        use std::io::Write;
        use std::process::{Command, Stdio};

        let mut child = Command::new("sh")
            .args(["-c", "read line; cd /; exec sleep 30"])
            .current_dir(std::env::temp_dir())
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let pid = child.id();
        let mut scanner = Scanner::new();
        let before = scanner.processes().get(pid).cloned();
        child.stdin.take().unwrap().write_all(b"\n").unwrap();
        let after = (0..200).find_map(|_| {
            std::thread::sleep(std::time::Duration::from_millis(10));
            let table = scanner.processes();
            table.get(pid).filter(|proc| proc.name == "sleep").cloned()
        });
        child.kill().unwrap();
        child.wait().unwrap();
        let before = before.expect("the shell runs");
        assert_ne!(before.name, "sleep");
        assert_ne!(before.cwd.as_deref(), Some("/"));
        let after = after.expect("the shell became the program");
        assert_eq!(after.cwd.as_deref(), Some("/"));
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn this_process_is_told_apart_and_belongs_to_this_user() {
        let me = std::process::id();
        assert!(start_token(me).is_some());
        assert_eq!(start_token(me), start_token(me));
        assert!(same_user(me));
        let environment = environ_vars(me, &["PATH", "III_NO_SUCH_VARIABLE"]).unwrap();
        assert_eq!(environment.get("PATH"), std::env::var("PATH").ok().as_ref());
        assert_eq!(environment.len(), 1);
        let mut scanner = Scanner::new();
        scanner.processes();
        assert!(
            scanner
                .started_at_ms(me)
                .is_some_and(|ms| ms > 1_704_067_200_000)
        );
    }

    #[test]
    fn scanning_this_machine_finds_this_process() {
        let mut scanner = Scanner::new();
        let table = scanner.processes();
        assert!(table.get(std::process::id()).is_some());
    }
}
