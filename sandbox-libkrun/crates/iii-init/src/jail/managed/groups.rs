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
    let uid = unsafe { libc::getuid() };
    if unsafe { libc::unshare(libc::CLONE_NEWUSER) } < 0 {
        return Err(io::Error::last_os_error());
    }
    // Only the parent writes gid_map; setgroups stays `allow`.
    std::fs::write("/proc/self/uid_map", format!("{uid} {uid} 1"))?;
    super::sys::send_msg(ctl, frame::GIDMAP)?;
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
    use std::os::fd::{AsRawFd, FromRawFd};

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

    /// A's real drop, with the real helper run here as the boot owner runs
    /// it, then the jail's own nested namespaces. Skips without uidmap, a
    /// subgid range, a second group or a user namespace (CI proves it).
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
        // A user namespace with the own uid map, as A's first step.
        let probe = unsafe { libc::fork() };
        if probe == 0 {
            let ok = unsafe { libc::unshare(libc::CLONE_NEWUSER) } == 0
                && std::fs::write("/proc/self/uid_map", format!("{uid} {uid} 1")).is_ok();
            unsafe { libc::_exit(if ok { 0 } else { 77 }) }
        }
        let mut status = 0;
        unsafe { libc::waitpid(probe, &mut status, 0) };
        if !libc::WIFEXITED(status) || libc::WEXITSTATUS(status) != 0 {
            return skip("no user namespace here");
        }
        let mut fds = [0; 2];
        assert_eq!(
            unsafe {
                libc::socketpair(
                    libc::AF_UNIX,
                    libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC,
                    0,
                    fds.as_mut_ptr(),
                )
            },
            0
        );
        let (parent, child) = unsafe {
            (
                std::os::unix::net::UnixStream::from_raw_fd(fds[0]),
                std::os::unix::net::UnixStream::from_raw_fd(fds[1]),
            )
        };
        let pid = unsafe { libc::fork() };
        assert!(pid >= 0);
        if pid == 0 {
            drop(parent);
            let nnp = unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) } == 0;
            let code = match drop_extra(child.as_raw_fd(), gid).and_then(|()| {
                super::super::super::enter_namespaces().map_err(|e| io::Error::other(e.to_string()))
            }) {
                Ok(()) if nnp => 0,
                Ok(()) => 2,
                Err(e) => {
                    let _ = writeln!(io::stderr(), "drop: {e}");
                    1
                }
            };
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
        assert!(
            libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0,
            "{status:#x}"
        );
    }
}
