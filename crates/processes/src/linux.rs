//! Linux listening sockets: LISTEN rows of `/proc/net/tcp{,6}` give socket
//! inodes, and `/proc/<pid>/fd/*` links (`socket:[<inode>]`) give their
//! owners. Not every process has a readable fd table: another user's has none,
//! for root neither without CAP_SYS_PTRACE (a container), nor has one of this
//! user that isn't dumpable. There, there is the port and nothing else.
//!
//! Reading every fd link of every process is the expensive part, so owners
//! are cached by inode, also that there was none to find. The fd walk only runs
//! for a LISTEN inode that is new or that its owner no longer holds, and once in
//! [`SEARCH_AGAIN`] while there is one without an owner.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::{AddressFamily, ForeignPort, NetEntry, ProcTable, SocketListener, parse_proc_net_tcp};

/// How long a socket nobody was found for is left at that. A program can become
/// readable later, but most never do, and a search reads every process.
const SEARCH_AGAIN: Duration = Duration::from_secs(60);

/// Who holds each listening socket, as the last search found it.
#[derive(Debug, Default)]
pub struct Owners {
    /// By the socket's inode. `None`: nobody whose fd table can be read.
    by_inode: HashMap<u64, Option<u32>>,
    searched_at: Option<Instant>,
}

fn current_uid() -> u32 {
    // SAFETY: getuid has no preconditions and cannot fail.
    unsafe { libc::getuid() }
}

fn socket_inodes(pid: u32) -> Vec<u64> {
    let Ok(entries) = std::fs::read_dir(format!("/proc/{pid}/fd")) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let target = std::fs::read_link(entry.path()).ok()?;
            let target = target.to_str()?;
            target
                .strip_prefix("socket:[")?
                .strip_suffix(']')?
                .parse()
                .ok()
        })
        .collect()
}

pub fn open_files(pids: &[u32], keep: impl Fn(&Path) -> bool) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = pids
        .iter()
        .filter_map(|pid| std::fs::read_dir(format!("/proc/{pid}/fd")).ok())
        .flat_map(|entries| entries.flatten())
        .filter_map(|entry| std::fs::read_link(entry.path()).ok())
        .filter(|target| target.is_absolute() && keep(target))
        .collect();
    out.sort();
    out.dedup();
    out
}

/// The whole environment `pid` was started with, empty when there was none.
pub fn environ(pid: u32) -> Option<Vec<String>> {
    let read = |file: &str| std::fs::read(format!("/proc/{pid}/{file}")).ok();
    let mut environ = read("environ")?;
    if environ.is_empty() {
        // So reads one that has ended or is just being started, too. Those have no
        // command line either.
        if read("cmdline")?.is_empty() {
            return None;
        }
        environ = read("environ")?;
    }
    if environ.is_empty() {
        return Some(Vec::new());
    }
    Some(
        environ
            .split(|byte| *byte == 0)
            .map(|entry| String::from_utf8_lossy(entry).into_owned())
            .collect(),
    )
}

pub fn same_user(pid: u32) -> bool {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(format!("/proc/{pid}")).is_ok_and(|meta| meta.uid() == current_uid())
}

/// Field `index` after the name in `/proc/<pid>/stat`, `0` being the state.
/// The name may hold anything, also spaces, parentheses and bytes that are no
/// text, so the fields are counted after its closing parenthesis.
fn stat_field(pid: u32, index: usize) -> Option<String> {
    let stat = std::fs::read(format!("/proc/{pid}/stat")).ok()?;
    let stat = String::from_utf8_lossy(&stat);
    let (_, rest) = stat.rsplit_once(')')?;
    rest.split_whitespace().nth(index).map(str::to_string)
}

pub fn parent(pid: u32) -> Option<u32> {
    stat_field(pid, 1)?.parse().ok()
}

/// `starttime`, field 22 of the whole line.
pub fn start_ticks(pid: u32) -> Option<u64> {
    stat_field(pid, 19)?.parse().ok()
}

/// Whether `pid` has a controlling terminal (`tty_nr`).
pub fn has_terminal(pid: u32) -> bool {
    stat_field(pid, 4).is_some_and(|tty| tty != "0")
}

/// Every process there is now.
fn pids() -> impl Iterator<Item = u32> {
    std::fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
}

/// The processes of group `group`, without the ended ones nobody has waited
/// for yet.
pub fn group_members(group: u32) -> Vec<u32> {
    pids()
        .filter(|pid| super::process_group(*pid) == Some(group) && is_running(*pid))
        .collect()
}

pub fn is_running(pid: u32) -> bool {
    stat_field(pid, 0).is_some_and(|state| state != "Z" && state != "X")
}

/// Who holds each socket of `live`, as far as it can be read. Looks at the
/// processes there are now, not at a table read before the sockets were: a
/// server that has just started would be missing there, and then count as one
/// that can't be read for as long as it runs.
fn holders(live: &HashSet<u64>) -> HashMap<u64, u32> {
    let mut found = HashMap::new();
    for pid in pids() {
        for inode in socket_inodes(pid) {
            if live.contains(&inode) {
                // A socket inherited across fork shows up in several fd
                // tables; the lowest pid is the one that opened it.
                found
                    .entry(inode)
                    .and_modify(|owner| *owner = pid.min(*owner))
                    .or_insert(pid);
            }
        }
    }
    found
}

impl Owners {
    /// Brings them up to date for `rows`. `sockets_of` reads one process, and only
    /// those that were found before are asked. `search` reads all: when a socket is
    /// new or its owner let go of it, and after [`SEARCH_AGAIN`] when one has none.
    fn update(
        &mut self,
        rows: &[NetEntry],
        now: Instant,
        sockets_of: impl Fn(u32) -> Vec<u64>,
        search: impl FnOnce(&HashSet<u64>) -> HashMap<u64, u32>,
    ) {
        let live: HashSet<u64> = rows.iter().map(|row| row.inode).collect();
        self.by_inode.retain(|inode, _| live.contains(inode));
        // An owner may have closed its socket and live on, while a program it
        // started still has it.
        let owners: HashSet<u32> = self.by_inode.values().flatten().copied().collect();
        let held: HashSet<(u32, u64)> = owners
            .into_iter()
            .flat_map(|pid| sockets_of(pid).into_iter().map(move |inode| (pid, inode)))
            .collect();
        self.by_inode
            .retain(|inode, owner| owner.is_none_or(|pid| held.contains(&(pid, *inode))));

        let unknown = live.iter().any(|inode| !self.by_inode.contains_key(inode));
        let without_owner = self.by_inode.values().any(Option::is_none);
        let long_ago = self
            .searched_at
            .is_none_or(|at| now.duration_since(at) >= SEARCH_AGAIN);
        if unknown || (without_owner && long_ago) {
            let found = search(&live);
            self.by_inode = live
                .into_iter()
                .map(|inode| (inode, found.get(&inode).copied()))
                .collect();
            self.searched_at = Some(now);
        }
    }
}

impl From<NetEntry> for ForeignPort {
    fn from(row: NetEntry) -> Self {
        Self {
            port: row.port,
            address: row.address,
        }
    }
}

pub fn listeners(
    table: &ProcTable,
    owners: &mut Owners,
) -> Result<(Vec<SocketListener>, Vec<ForeignPort>), String> {
    let uid = current_uid();
    let mut rows = Vec::new();
    for (path, family) in [
        ("/proc/net/tcp", AddressFamily::Ipv4),
        ("/proc/net/tcp6", AddressFamily::Ipv6),
    ] {
        match std::fs::read_to_string(path) {
            Ok(content) => rows.extend(parse_proc_net_tcp(&content, family)),
            Err(error) if family == AddressFamily::Ipv6 => {
                tracing::debug!(%error, "no IPv6 socket table");
            }
            Err(error) => return Err(format!("cannot read {path}: {error}")),
        }
    }
    // Of another user's there is no use in searching, except for root.
    let (rows, others): (Vec<_>, Vec<_>) =
        rows.into_iter().partition(|row| uid == 0 || row.uid == uid);
    owners.update(&rows, Instant::now(), socket_inodes, holders);

    let mut out = Vec::new();
    let mut foreign: Vec<ForeignPort> = others.into_iter().map(ForeignPort::from).collect();
    for row in rows {
        match owners.by_inode.get(&row.inode).copied().flatten() {
            // One that isn't in the table yet is there in the next reading.
            Some(pid) if table.get(pid).is_none() => {}
            Some(pid) => out.push(SocketListener {
                pid,
                port: row.port,
                address: row.address,
                family: row.family,
            }),
            None => foreign.push(row.into()),
        }
    }
    out.sort_by(|a, b| {
        (a.port, a.family as u8, &a.address).cmp(&(b.port, b.family as u8, &b.address))
    });
    out.dedup();
    Ok((out, foreign))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_a_socket_this_test_listens_on() {
        let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = socket.local_addr().unwrap().port();
        let mut scanner = super::super::Scanner::new();
        let table = scanner.processes();
        let mut owners = Owners::default();
        let (found, foreign) = listeners(&table, &mut owners).unwrap();
        let mine = found
            .iter()
            .find(|listener| listener.port == port)
            .expect("the test's own listener is reported");
        assert_eq!(mine.pid, std::process::id());
        assert_eq!(mine.address, "127.0.0.1");
        assert!(foreign.iter().all(|other| other.port != port));
        // A second scan reuses the cached owners.
        let (again, _) = listeners(&table, &mut owners).unwrap();
        assert!(again.iter().any(|listener| listener.port == port));
    }

    fn rows(inodes: &[u64]) -> Vec<NetEntry> {
        let row = |inode: &u64| NetEntry {
            inode: *inode,
            address: "127.0.0.1".to_string(),
            port: 5432,
            uid: 999,
            family: AddressFamily::Ipv4,
        };
        inodes.iter().map(row).collect()
    }

    #[test]
    fn a_socket_without_a_readable_owner_is_searched_for_once_in_a_while() {
        let start = Instant::now();
        let mut owners = Owners::default();
        let mut searches = 0;
        // Socket 1 is held by process 7. Of the others nobody is found, until
        // process 8 lets itself be read.
        let mut searches_after = |inodes: &[u64], seconds: u64, readable: bool| {
            let now = start + Duration::from_secs(seconds);
            let sockets_of = |pid| if pid == 7 { vec![1] } else { vec![2] };
            owners.update(&rows(inodes), now, sockets_of, |live| {
                searches += 1;
                let mut found = HashMap::from([(1, 7)]);
                if readable {
                    found.insert(2, 8);
                }
                found.retain(|inode, _| live.contains(inode));
                found
            });
            let owner = |inode| owners.by_inode.get(&inode).copied();
            (searches, owner(1), owner(2))
        };
        let (held, nobody) = (Some(Some(7)), Some(None));
        assert_eq!(searches_after(&[1, 2], 0, false), (1, held, nobody));
        assert_eq!(searches_after(&[1, 2], 3, false), (1, held, nobody));
        // A new one is a reason to search.
        assert_eq!(searches_after(&[1, 2, 3], 6, false), (2, held, nobody));
        // One that is gone is forgotten.
        assert_eq!(searches_after(&[1], 9, false), (2, held, None));
        assert_eq!(searches_after(&[1, 2], 12, false), (3, held, nobody));
        // So is time, counted from the last search, and it starts anew.
        assert_eq!(searches_after(&[1, 2], 71, true), (3, held, nobody));
        assert_eq!(searches_after(&[1, 2], 72, false), (4, held, nobody));
        assert_eq!(searches_after(&[1, 2], 131, true), (4, held, nobody));
        let found = Some(Some(8));
        assert_eq!(searches_after(&[1, 2], 132, true), (5, held, found));
        // Every one has its owner now, so there is nothing to search for.
        assert_eq!(searches_after(&[1, 2], 900, true), (5, held, found));
    }

    /// A program opened the port, started another one with it, and closed its own.
    #[test]
    fn a_socket_belongs_to_the_one_that_still_holds_it() {
        use std::os::fd::OwnedFd;
        use std::process::{Command, Stdio};

        let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = socket.local_addr().unwrap().port();
        let inherited = OwnedFd::from(socket.try_clone().unwrap());
        let mut child = Command::new("sleep")
            .arg("30")
            .stdin(Stdio::from(inherited))
            .spawn()
            .unwrap();
        let mut scanner = super::super::Scanner::new();
        let mut owner = || {
            let table = scanner.processes();
            let found = scanner.listeners(&table).unwrap();
            found.iter().find(|it| it.port == port).map(|it| it.pid)
        };
        let before = owner();
        drop(socket);
        let after = owner();
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(before, Some(std::process::id()));
        assert_eq!(after, Some(child.id()));
    }

    #[test]
    fn reads_this_process_files_environment_and_start() {
        let path =
            std::env::temp_dir().join(format!("tmux-open-files-{}.jsonl", std::process::id()));
        let file = std::fs::File::create(&path).unwrap();
        let found = open_files(&[std::process::id()], |p| p == path.as_path());
        drop(file);
        let _ = std::fs::remove_file(&path);
        assert_eq!(found, vec![path]);

        assert_eq!(
            super::super::environ_var(std::process::id(), "PATH"),
            std::env::var("PATH").ok()
        );
        assert_eq!(
            super::super::environ_var(std::process::id(), "TMUX_WORKER_NO_SUCH_VAR"),
            None
        );
        assert!(start_ticks(std::process::id()).is_some_and(|ticks| ticks > 0));
    }

    #[test]
    fn a_program_whose_name_is_no_text_is_read_like_any_other() {
        use std::os::unix::ffi::OsStringExt;
        use std::os::unix::process::CommandExt;

        let folder = std::env::temp_dir().join(format!("processes-no-text-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        // The system names a program by its file.
        let program = folder.join(std::ffi::OsString::from_vec(b"x) \xff\xfe (".to_vec()));
        std::os::unix::fs::symlink("/bin/sleep", &program).unwrap();
        let mut child = std::process::Command::new(&program)
            .arg0("sleep")
            .arg("30")
            .process_group(0)
            .spawn()
            .unwrap();
        let pid = child.id();
        let name = std::fs::read(format!("/proc/{pid}/comm")).unwrap();
        let read = (parent(pid), is_running(pid), group_members(pid));
        let start = start_ticks(pid);
        child.kill().unwrap();
        child.wait().unwrap();
        std::fs::remove_dir_all(&folder).unwrap();
        assert!(String::from_utf8(name).is_err(), "its name is text");
        assert_eq!(read, (Some(std::process::id()), true, vec![pid]));
        assert!(start.is_some_and(|ticks| ticks > 0));
    }

    #[test]
    fn an_empty_environment_is_read_and_an_ended_programs_is_not() {
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .env_clear()
            .spawn()
            .unwrap();
        let read = || super::super::environ_vars(child.id(), &["PATH"]);
        let while_it_runs = read();
        // Ended, and not waited for: it is still there, and reads as empty.
        // SAFETY: a process this test started and has not waited for.
        unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGKILL) };
        let ended = (0..200).any(|_| {
            std::thread::sleep(Duration::from_millis(10));
            stat_field(child.id(), 0).as_deref() == Some("Z")
        });
        let after = read();
        child.wait().unwrap();
        assert_eq!(while_it_runs, Some(HashMap::new()));
        assert!(ended);
        assert_eq!(after, None);
    }
}
