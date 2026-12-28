//! A drops the adapter's supplementary groups before its own namespaces.
//! A has `no_new_privs` and cannot run the setuid `newgidmap`; its parent,
//! the boot owner, runs it on A (`src/cli/sealed_jail/groups/gidmap.rs`).
//!
//! ```text
//! A: unshare(user), uid_map "<uid> <uid> 1" ── GIDMAP ──> boot owner
//!                       newgidmap <A> <gid> <gid> 1 <s> <s> 1, read-back
//! A <── GIDMAP_DONE ───────────────────────────────────────┘
//! A: setgroups(1, [gid]), capset(0), verify_entry unchanged
//! ```
//!
//! The second range (`s`, from `/etc/subgid`) keeps `setgroups` at
//! `allow`. The jail's own namespaces nest in this one as before.
use super::{frame, security, unsupported};
use std::io;
use std::os::fd::RawFd;

/// The steps after the parent's map. A test fakes them.
pub(super) trait Kernel {
    fn setgroups(&mut self, groups: &[libc::gid_t]) -> io::Result<()>;
    fn clear_capabilities(&mut self) -> io::Result<()>;
    fn status(&mut self) -> io::Result<String>;
}

/// Leaves `gid` as A's one group, with no capability, in an outer user
/// namespace that maps A's own uid and gid.
pub(super) fn drop_extra(ctl: RawFd, gid: u32) -> io::Result<()> {
    outer(ctl)?;
    finish(gid, &mut Host)
}

fn outer(ctl: RawFd) -> io::Result<()> {
    use iii_door::userns::{ScopedUserNsError, enter_user_ns_own_uid_scoped_dumpable};
    let uid = unsafe { libc::getuid() };
    // Only the parent writes gid_map; setgroups stays `allow`. A is
    // dumpable only around the unshare and its own uid_map write: the
    // parent's newgidmap writes the gid_map of a non-dumpable A.
    enter_user_ns_own_uid_scoped_dumpable(uid).map_err(|e| match e {
        ScopedUserNsError::Unshare(e)
        | ScopedUserNsError::Maps(e)
        | ScopedUserNsError::Dumpable(e) => e,
    })?;
    super::sys::send_msg(ctl, frame::GIDMAP)?;
    wait_done(ctl)
}

/// The boot owner's answer: exactly `GIDMAP_DONE`, nothing else, no end.
fn wait_done(ctl: RawFd) -> io::Result<()> {
    let mut reply = [0u8; 64];
    let n = loop {
        let n = unsafe { libc::recv(ctl, reply.as_mut_ptr().cast(), reply.len(), 0) };
        if n < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
            continue;
        }
        break n;
    };
    if n < 0 {
        return Err(io::Error::last_os_error());
    }
    if reply.get(..n as usize) != Some(frame::GIDMAP_DONE) {
        return Err(unsupported("the boot owner did not map the group ids"));
    }
    Ok(())
}

/// `setgroups(1, [gid])`, never `setgroups(0)`, then the unchanged entry rule.
fn finish(gid: u32, k: &mut impl Kernel) -> io::Result<()> {
    k.setgroups(&[gid])?;
    k.clear_capabilities()?;
    security::verify_entry(&k.status()?)
}

struct Host;
impl Kernel for Host {
    fn setgroups(&mut self, groups: &[libc::gid_t]) -> io::Result<()> {
        if unsafe { libc::setgroups(groups.len(), groups.as_ptr()) } < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
    fn clear_capabilities(&mut self) -> io::Result<()> {
        let header = super::super::CapHeader {
            version: super::super::LINUX_CAPABILITY_VERSION_3,
            pid: 0,
        };
        let data = [super::super::CapData::default(); 2];
        if unsafe { libc::syscall(libc::SYS_capset, &header, data.as_ptr()) } < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
    fn status(&mut self) -> io::Result<String> {
        std::fs::read_to_string("/proc/self/status")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

    /// A status as after the outer unshare: every capability of the new
    /// namespace, and the adapter's groups until `setgroups`.
    struct Fake {
        groups: Vec<u32>,
        caps: bool,
        calls: Vec<String>,
    }
    impl Kernel for Fake {
        fn setgroups(&mut self, groups: &[libc::gid_t]) -> io::Result<()> {
            self.calls.push(format!("setgroups {groups:?}"));
            self.groups = groups.to_vec();
            Ok(())
        }
        fn clear_capabilities(&mut self) -> io::Result<()> {
            self.calls.push("capset 0".into());
            self.caps = false;
            Ok(())
        }
        fn status(&mut self) -> io::Result<String> {
            self.calls.push("status".into());
            let groups: Vec<_> = self.groups.iter().map(u32::to_string).collect();
            let cap = if self.caps { "1ffffffffff" } else { "0" };
            Ok(format!(
                "Uid:\t10\t10\t10\t10\nGid:\t20\t20\t20\t20\nGroups:\t{}\n\
                 CapInh:\t0\nCapPrm:\t{cap}\nCapEff:\t{cap}\nCapBnd:\t1ff\nCapAmb:\t0\nNoNewPrivs:\t1\n",
                groups.join(" ")
            ))
        }
    }
    fn fake() -> Fake {
        Fake {
            groups: vec![4, 20, 27],
            caps: true,
            calls: vec![],
        }
    }

    /// The service gid is the one group left, then the unchanged entry rule.
    #[test]
    fn the_drop_sets_the_service_gid_alone_then_verifies_the_entry() {
        let mut k = fake();
        finish(20, &mut k).unwrap();
        assert_eq!(k.calls, ["setgroups [20]", "capset 0", "status"]);
        assert_eq!(k.groups, [20]);
    }

    /// The groups or capabilities left by a failed step fail the entry rule.
    #[test]
    fn a_drop_that_leaves_a_group_or_a_capability_is_refused() {
        struct Skip(Fake, bool);
        impl Kernel for Skip {
            fn setgroups(&mut self, g: &[libc::gid_t]) -> io::Result<()> {
                if self.1 { self.0.setgroups(g) } else { Ok(()) }
            }
            fn clear_capabilities(&mut self) -> io::Result<()> {
                if self.1 {
                    Ok(())
                } else {
                    self.0.clear_capabilities()
                }
            }
            fn status(&mut self) -> io::Result<String> {
                self.0.status()
            }
        }
        for groups_dropped in [false, true] {
            let err = finish(20, &mut Skip(fake(), groups_dropped)).unwrap_err();
            let expected = if groups_dropped {
                "capability"
            } else {
                "supplementary service group"
            };
            assert!(err.to_string().contains(expected), "{err}");
        }
    }

    fn pair() -> (RawFd, RawFd) {
        let mut fds = [0; 2];
        let ok = unsafe {
            libc::socketpair(
                libc::AF_UNIX,
                libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC,
                0,
                fds.as_mut_ptr(),
            )
        };
        assert_eq!(ok, 0);
        (fds[0], fds[1])
    }

    /// Only the exact `GIDMAP_DONE` frame; a prefix, a longer frame, another
    /// tag or the boot owner's end is refused.
    #[test]
    fn the_launcher_waits_for_the_exact_done_frame() {
        let (a, b) = pair();
        let (a, b) = unsafe { (OwnedFd::from_raw_fd(a), OwnedFd::from_raw_fd(b)) };
        let longer = [frame::GIDMAP_DONE, b"x"].concat();
        let cases: [(&[u8], bool); 6] = [
            (frame::GIDMAP_DONE, true),
            (b"iii-jail/gidmap-done/", false),
            (&longer, false),
            (b"iii-jail/gidmap-done/1\n", false),
            (frame::GIDMAP, false),
            (frame::TAP, false),
        ];
        for (reply, ok) in cases {
            super::super::sys::send_msg(b.as_raw_fd(), reply).unwrap();
            assert_eq!(wait_done(a.as_raw_fd()).is_ok(), ok, "{reply:?}");
        }
        drop(b);
        assert!(wait_done(a.as_raw_fd()).is_err(), "the end");
    }

    /// `path` into `buf` with raw syscalls: no allocation in a forked child.
    fn slurp<'a>(path: &std::ffi::CStr, buf: &'a mut [u8]) -> Option<&'a [u8]> {
        let fd = unsafe { libc::open(path.as_ptr(), libc::O_RDONLY | libc::O_CLOEXEC) };
        if fd < 0 {
            return None;
        }
        let mut n = 0;
        while n < buf.len() {
            let r = unsafe { libc::read(fd, buf[n..].as_mut_ptr().cast(), buf.len() - n) };
            if r <= 0 {
                break;
            }
            n += r as usize;
        }
        unsafe { libc::close(fd) };
        (n < buf.len()).then_some(&buf[..n])
    }
    fn write_raw(path: &std::ffi::CStr, text: &[u8]) -> bool {
        let fd = unsafe { libc::open(path.as_ptr(), libc::O_WRONLY | libc::O_CLOEXEC) };
        let ok = fd >= 0
            && unsafe { libc::write(fd, text.as_ptr().cast(), text.len()) } == text.len() as isize;
        if fd >= 0 {
            unsafe { libc::close(fd) };
        }
        ok
    }
    /// The words after `key` on its line (or of the whole text when `key`
    /// is empty and the text is one line) are exactly `want`. No allocation.
    fn words_are(text: &[u8], key: &[u8], want: &[&[u8]]) -> bool {
        let mut lines = text.split(|&b| b == b'\n').filter(|l| !l.is_empty());
        let line = if key.is_empty() {
            match (lines.next(), lines.next()) {
                (Some(line), None) => line,
                _ => return false,
            }
        } else {
            match lines.find(|l| l.starts_with(key)) {
                Some(line) => &line[key.len()..],
                None => return false,
            }
        };
        let mut words = line
            .split(|b| b.is_ascii_whitespace())
            .filter(|w| !w.is_empty());
        want.iter().all(|w| words.next() == Some(*w)) && words.next().is_none()
    }

    #[test]
    fn the_fact_reader_matches_whole_word_lists() {
        let status = b"Uid:\t0\t0\t0\t0\nGroups:\t0 \nNoNewPrivs:\t1\n";
        assert!(words_are(status, b"Groups:", &[b"0"]));
        assert!(!words_are(status, b"Groups:", &[]));
        assert!(!words_are(b"Groups:\t0 65534\n", b"Groups:", &[b"0"]));
        assert!(!words_are(b"Groups:\t\n", b"Groups:", &[b"0"]));
        assert!(words_are(status, b"Uid:", &[b"0", b"0", b"0", b"0"]));
        assert!(!words_are(status, b"Gid:", &[b"0"]));
        assert!(words_are(
            b"         0       1000          1\n",
            b"",
            &[b"0", b"1000", b"1"]
        ));
        assert!(!words_are(
            b"0 1000 1\n1 2 1\n",
            b"",
            &[b"0", b"1000", b"1"]
        ));
        assert!(!words_are(b"0 1000 10\n", b"", &[b"0", b"1000", b"1"]));
    }

    /// A's real drop, with the real helper run here as the boot owner runs
    /// it, then the jail's own nested namespaces. The child reads its own
    /// facts after each step and exits with one code per wrong fact. It
    /// uses raw syscalls and fixed buffers; only `drop_extra` and
    /// `enter_namespaces`, the code under test, allocate. Skips without
    /// uidmap, a subgid range, a second group or a user namespace (CI
    /// proves it).
    #[test]
    fn the_real_drop_leaves_the_service_gid_and_the_jail_namespaces_nest() {
        use std::io::{Read, Write};
        let skip = |why: &str| eprintln!("[skip] {why}");
        let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
        let mut groups = [0 as libc::gid_t; 256];
        let n = unsafe { libc::getgroups(256, groups.as_mut_ptr()) };
        if groups[..n.max(0) as usize].iter().all(|&g| g == gid) {
            return skip("no second group");
        }
        if !std::path::Path::new("/usr/bin/newgidmap").exists() {
            return skip("no /usr/bin/newgidmap");
        }
        let pw = unsafe { libc::getpwuid(uid) };
        let name = (!pw.is_null()).then(|| {
            unsafe { std::ffi::CStr::from_ptr((*pw).pw_name) }
                .to_string_lossy()
                .into_owned()
        });
        let subgid = std::fs::read_to_string("/etc/subgid").unwrap_or_default();
        let s = subgid.lines().find_map(|line| {
            let [owner, start, count] = line.split(':').collect::<Vec<_>>()[..] else {
                return None;
            };
            if Some(owner) != name.as_deref() && owner != uid.to_string() {
                return None;
            }
            let (start, count) = (start.parse::<u32>().ok()?, count.parse::<u32>().ok()?);
            (start..start.checked_add(count)?).find(|&g| g != gid && g != 0)
        });
        let Some(s) = s else {
            return skip("no /etc/subgid range");
        };
        // Every text the children use is made before the forks.
        let (uid_s, gid_s) = (uid.to_string(), gid.to_string());
        let own_uid = format!("{uid} {uid} 1");
        // A user namespace with the own uid map, as A's first step.
        let probe = unsafe { libc::fork() };
        if probe == 0 {
            let ok = unsafe { libc::unshare(libc::CLONE_NEWUSER) } == 0
                && write_raw(c"/proc/self/uid_map", own_uid.as_bytes());
            unsafe { libc::_exit(if ok { 0 } else { 77 }) }
        }
        let mut status = 0;
        unsafe { libc::waitpid(probe, &mut status, 0) };
        if !libc::WIFEXITED(status) || libc::WEXITSTATUS(status) != 0 {
            return skip("no user namespace here");
        }
        let (parent, child) = pair();
        let (parent, child) = unsafe {
            (
                std::os::unix::net::UnixStream::from_raw_fd(parent),
                OwnedFd::from_raw_fd(child),
            )
        };
        // The child's facts: one exit code each.
        const FACTS: [(i32, &str); 12] = [
            (3, "no_new_privs could not be set"),
            (4, "drop_extra failed"),
            (5, "Groups is not [gid] after the drop"),
            (6, "enter_namespaces failed"),
            (10, "/proc/self/status is unreadable"),
            (11, "Groups is not [0] in the jail"),
            (12, "Uid is not 0 in the jail"),
            (13, "Gid is not 0 in the jail"),
            (14, "NoNewPrivs is not 1"),
            (20, "uid_map is not 0 <uid> 1"),
            (21, "gid_map is not 0 <gid> 1"),
            (22, "setgroups is not deny"),
        ];
        let pid = unsafe { libc::fork() };
        assert!(pid >= 0);
        if pid == 0 {
            drop(parent);
            let code = (|| {
                let mut buf = [0u8; 4096];
                let zero: [&[u8]; 4] = [b"0"; 4];
                if unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) } != 0 {
                    return 3;
                }
                if drop_extra(child.as_raw_fd(), gid).is_err() {
                    return 4;
                }
                match slurp(c"/proc/self/status", &mut buf) {
                    Some(t) if words_are(t, b"Groups:", &[gid_s.as_bytes()]) => {}
                    _ => return 5,
                }
                if super::super::super::enter_namespaces().is_err() {
                    return 6;
                }
                let Some(status) = slurp(c"/proc/self/status", &mut buf) else {
                    return 10;
                };
                for (key, want, code) in [
                    (&b"Groups:"[..], &[&b"0"[..]][..], 11),
                    (b"Uid:", &zero[..], 12),
                    (b"Gid:", &zero[..], 13),
                    (b"NoNewPrivs:", &[&b"1"[..]][..], 14),
                ] {
                    if !words_are(status, key, want) {
                        return code;
                    }
                }
                for (path, want, code) in [
                    (
                        c"/proc/self/uid_map",
                        [&b"0"[..], uid_s.as_bytes(), b"1"],
                        20,
                    ),
                    (
                        c"/proc/self/gid_map",
                        [&b"0"[..], gid_s.as_bytes(), b"1"],
                        21,
                    ),
                ] {
                    match slurp(path, &mut buf) {
                        Some(t) if words_are(t, b"", &want) => {}
                        _ => return code,
                    }
                }
                match slurp(c"/proc/self/setgroups", &mut buf) {
                    Some(t) if words_are(t, b"", &[b"deny"]) => 0,
                    _ => 22,
                }
            })();
            unsafe { libc::_exit(code) }
        }
        drop(child);
        parent
            .set_read_timeout(Some(std::time::Duration::from_secs(10)))
            .unwrap();
        let mut request = [0u8; 64];
        let n = (&parent).read(&mut request).unwrap();
        assert_eq!(&request[..n], frame::GIDMAP);
        let (g, s) = (gid.to_string(), s.to_string());
        let helper = std::process::Command::new("/usr/bin/newgidmap")
            .args([&pid.to_string(), &g, &g, "1", &s, &s, "1"])
            .env_clear()
            .status()
            .unwrap();
        assert!(helper.success(), "newgidmap {helper}");
        (&parent).write_all(frame::GIDMAP_DONE).unwrap();
        let mut status = 0;
        assert_eq!(unsafe { libc::waitpid(pid, &mut status, 0) }, pid);
        assert!(libc::WIFEXITED(status), "{status:#x}");
        let code = libc::WEXITSTATUS(status);
        let fact = FACTS.iter().find(|(c, _)| *c == code).map(|(_, f)| *f);
        assert_eq!(code, 0, "{}", fact.unwrap_or("unknown exit code"));
    }
}
