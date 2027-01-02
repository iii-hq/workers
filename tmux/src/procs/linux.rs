//! Linux listening sockets: LISTEN rows of `/proc/net/tcp{,6}` give socket
//! inodes, and `/proc/<pid>/fd/*` links (`socket:[<inode>]`) give their
//! owners. Only this user's processes have readable fd tables, which is
//! exactly the set worth showing.
//!
//! Reading every fd link of every process is the expensive part, so owners
//! are cached by inode and the fd walk only runs when a LISTEN inode has no
//! cached owner that still holds it: a process between its fork and its exec
//! holds its parent's sockets for a moment.

use std::collections::{HashMap, HashSet};
use std::ffi::CString;
use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use super::{ProcTable, SocketListener, parse_proc_net_tcp};
use crate::model::AddressFamily;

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

pub fn environ(pid: u32) -> Vec<String> {
    std::fs::read(format!("/proc/{pid}/environ"))
        .unwrap_or_default()
        .split(|byte| *byte == 0)
        .filter(|entry| !entry.is_empty())
        .map(|entry| String::from_utf8_lossy(entry).into_owned())
        .collect()
}

pub fn has_own_files(pid: u32) -> Option<bool> {
    let mounts = |pid: &str| std::fs::read_link(format!("/proc/{pid}/ns/mnt")).ok();
    Some(mounts(&pid.to_string())? != mounts("self")?)
}

pub fn file_seen_by(pid: u32, path: &Path) -> io::Result<(u64, u64)> {
    let root = File::options()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_DIRECTORY)
        .open(format!("/proc/{pid}/root"))?;
    let path = CString::new(path.as_os_str().as_bytes())?;
    // SAFETY: open_how is plain data; all zeroes is a valid value.
    let mut how: libc::open_how = unsafe { std::mem::zeroed() };
    how.flags = (libc::O_PATH | libc::O_CLOEXEC) as u64;
    // Its links lead where they lead there, not to a folder of ours.
    how.resolve = libc::RESOLVE_IN_ROOT;
    // SAFETY: `path` ends in NUL, and `how` is as long as said.
    let fd = unsafe {
        libc::syscall(
            libc::SYS_openat2,
            root.as_raw_fd(),
            path.as_ptr(),
            &how,
            std::mem::size_of::<libc::open_how>(),
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the call above opened it, and nothing else owns it.
    let meta = unsafe { File::from_raw_fd(fd as RawFd) }.metadata()?;
    Ok((meta.dev(), meta.ino()))
}

pub fn in_container(pid: u32) -> bool {
    let read = |pid: &str, file: &str| std::fs::read_to_string(format!("/proc/{pid}/{file}")).ok();
    let there = pid.to_string();
    // It may share the numbers here (`docker run --pid=host`), not the disk.
    let own_root = || {
        let (here, there) = (read("self", "mountinfo")?, read(&there, "mountinfo")?);
        Some(root_mount(&here)? != root_mount(&there)?)
    };
    read(&there, "status").is_some_and(|status| has_own_pids(&status)) || own_root() == Some(true)
}

/// The device and the folder on it that are `/`, from `/proc/<pid>/mountinfo`
/// (`id parent device folder mountpoint …`). A later line covers an earlier.
fn root_mount(mountinfo: &str) -> Option<(&str, &str)> {
    mountinfo.lines().rev().find_map(|line| {
        let mut fields = line.split(' ').skip(2);
        let mount = (fields.next()?, fields.next()?);
        (fields.next()? == "/").then_some(mount)
    })
}

/// `status` (`/proc/<pid>/status`) lists more than one number for the
/// process: the one here and the one where it runs.
fn has_own_pids(status: &str) -> bool {
    status
        .lines()
        .find_map(|line| line.strip_prefix("NSpid:"))
        .is_some_and(|pids| pids.split_whitespace().count() > 1)
}

pub fn parent(pid: u32) -> Option<u32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // `pid (comm) state ppid …`, as in `start_ticks`.
    let (_, rest) = stat.rsplit_once(')')?;
    rest.split_whitespace().nth(1)?.parse().ok()
}

pub fn start_ticks(pid: u32) -> Option<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // `pid (comm) state ppid …`: comm may hold spaces and parentheses, so
    // count fields after its closing parenthesis; starttime is field 22.
    let (_, rest) = stat.rsplit_once(')')?;
    rest.split_whitespace().nth(19)?.parse().ok()
}

pub fn listeners(
    table: &ProcTable,
    owners: &mut HashMap<u64, u32>,
) -> Result<Vec<SocketListener>, String> {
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
    rows.retain(|row| uid == 0 || row.uid == uid);

    let live: HashSet<u64> = rows.iter().map(|row| row.inode).collect();
    let mut held: HashMap<u32, Vec<u64>> = HashMap::new();
    owners.retain(|inode, pid| {
        live.contains(inode)
            && table.get(*pid).is_some()
            && held
                .entry(*pid)
                .or_insert_with(|| socket_inodes(*pid))
                .contains(inode)
    });
    if live.iter().any(|inode| !owners.contains_key(inode)) {
        owners.clear();
        for proc in table.iter() {
            for inode in socket_inodes(proc.pid) {
                if live.contains(&inode) {
                    // A socket inherited across fork shows up in several fd
                    // tables; the lowest pid is the one that opened it.
                    owners
                        .entry(inode)
                        .and_modify(|owner| *owner = (*owner).min(proc.pid))
                        .or_insert(proc.pid);
                }
            }
        }
    }

    let mut out: Vec<SocketListener> = rows
        .into_iter()
        .filter_map(|row| {
            Some(SocketListener {
                pid: *owners.get(&row.inode)?,
                port: row.port,
                address: row.address,
                family: row.family,
            })
        })
        .collect();
    out.sort_by(|a, b| {
        (a.port, a.family as u8, &a.address).cmp(&(b.port, b.family as u8, &b.address))
    });
    out.dedup();
    Ok(out)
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
        let mut owners = HashMap::new();
        let found = listeners(&table, &mut owners).unwrap();
        let mine = found
            .iter()
            .find(|listener| listener.port == port)
            .expect("the test's own listener is reported");
        assert_eq!(mine.pid, std::process::id());
        assert_eq!(mine.address, "127.0.0.1");
        // A second scan reuses the cached owners.
        let again = listeners(&table, &mut owners).unwrap();
        assert!(again.iter().any(|listener| listener.port == port));
        // Not one that has let go of the socket, as a child has once it runs
        // its own program.
        let mut child = std::process::Command::new("sleep")
            .arg("60")
            .spawn()
            .unwrap();
        let table = scanner.processes();
        for owner in owners.values_mut().filter(|owner| **owner == mine.pid) {
            *owner = child.id();
        }
        let corrected = listeners(&table, &mut owners);
        let _ = child.kill();
        let _ = child.wait();
        assert!(corrected.unwrap().contains(mine));
    }

    #[test]
    fn a_folder_is_found_the_way_the_process_sees_it() {
        let base = std::env::temp_dir().join(format!("tmux-seen-{}", std::process::id()));
        std::fs::create_dir_all(base.join("team")).unwrap();
        std::os::unix::fs::symlink(base.join("team"), base.join("link")).unwrap();
        let meta = std::fs::metadata(base.join("team")).unwrap();
        let me = std::process::id();
        let seen = |name: &str| file_seen_by(me, &base.join(name));
        let (team, link, missing) = (seen("team"), seen("link"), seen("missing"));
        std::fs::remove_dir_all(&base).unwrap();
        assert_eq!(team.unwrap(), (meta.dev(), meta.ino()));
        assert_eq!(link.unwrap(), (meta.dev(), meta.ino()));
        assert_eq!(missing.unwrap_err().kind(), io::ErrorKind::NotFound);
        assert_eq!(has_own_files(me), Some(false));
        assert_eq!(has_own_files(0), None);
    }

    #[test]
    fn a_process_in_a_container_has_two_numbers() {
        assert!(!has_own_pids(
            "Name:\tclaude\nNSpid:\t4711\nNSpgid:\t4711\t1\n"
        ));
        assert!(has_own_pids("Name:\tclaude\nNSpid:\t4711\t7\n"));
        assert!(!has_own_pids("Name:\tclaude\n"));
        assert!(!in_container(std::process::id()));
    }

    #[test]
    fn a_container_has_a_root_of_its_own() {
        let host = "24 1 8:1 / / rw - ext4 /dev/root rw\n25 24 0:5 / /dev rw - devtmpfs udev rw\n";
        let docker =
            "812 700 0:61 / / rw - overlay overlay rw\n813 812 0:64 / /proc rw - proc proc rw\n";
        assert_eq!(root_mount(host), Some(("8:1", "/")));
        assert_eq!(root_mount(docker), Some(("0:61", "/")));
        assert_eq!(root_mount("25 24 0:5 / /dev rw - devtmpfs udev rw\n"), None);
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

        let path = std::env::var("PATH").unwrap();
        assert!(environ(std::process::id()).contains(&format!("PATH={path}")));
        assert!(environ(0).is_empty());
        assert!(start_ticks(std::process::id()).is_some_and(|ticks| ticks > 0));
    }
}
