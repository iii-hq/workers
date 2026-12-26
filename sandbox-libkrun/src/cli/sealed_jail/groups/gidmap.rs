//! The boot owner's half of the group drop (iii-init
//! `jail/managed/groups.rs`). A has `no_new_privs`; its parent has not, so
//! the parent runs the setuid `newgidmap` on its own child A:
//! `newgidmap <A> <gid> <gid> 1 <s> <s> 1`. `s` comes from `/etc/subgid`,
//! so newgidmap keeps A's `setgroups` at `allow` (CVE-2018-7169: with only
//! the own-gid line it writes `deny`). The manager works out the same plan
//! before admission.
use super::super::{frame, unsupported};
use nix::fcntl::{OFlag, OpenHow, ResolveFlag, openat2};
use std::{
    fs::{File, Metadata},
    io::{self, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
        unix::{fs::MetadataExt, net::UnixStream, process::CommandExt},
    },
    path::Path,
    process::{Child, Command, ExitStatus, Stdio},
    time::{Duration, Instant},
};

/// Never looked up in PATH.
pub(crate) const HELPER: &str = "/usr/bin/newgidmap";
const SUBGID: &str = "/etc/subgid";
const DEADLINE: Duration = Duration::from_secs(5);
/// At most this much of the helper's stderr reaches the console log.
const SAID: usize = 2048;

/// A checked helper and the two ranges for this adapter user.
#[derive(Debug)]
pub(crate) struct Plan {
    helper: File,
    gid: u32,
    s: u32,
}

impl Plan {
    /// Fails closed: `no_new_privs`, a gid that is not the passwd primary
    /// gid, a helper or `/etc/subgid` that fails its check, no usable range.
    pub(crate) fn prepare() -> io::Result<Self> {
        if unsafe { libc::prctl(libc::PR_GET_NO_NEW_PRIVS, 0, 0, 0, 0) } != 0 {
            return Err(unsupported(
                "the adapter runs with no_new_privs: newgidmap cannot run",
            ));
        }
        let (uid, gid) = (nix::unistd::getuid(), nix::unistd::getgid().as_raw());
        let user = nix::unistd::User::from_uid(uid)?;
        caller_ok(gid, user.as_ref().map(|u| u.gid.as_raw())).map_err(unsupported)?;
        let user = user.ok_or_else(|| unsupported("the adapter's uid has no passwd entry"))?;
        let root = File::open("/")?;
        let (helper, m) = walk(&root, Path::new(HELPER), OFlag::O_PATH, 0)?;
        if !helper_ok(m.is_file(), m.uid(), m.mode(), 0) {
            return Err(unsupported(
                "newgidmap is not a root-owned set-user-ID file that only root can write",
            ));
        }
        let (mut subgid, m) = walk(&root, Path::new(SUBGID), OFlag::O_RDONLY, 0)?;
        if !root_only(m.is_file(), m.uid(), m.mode(), 0) {
            return Err(unsupported("/etc/subgid is writable by others than root"));
        }
        let mut text = String::new();
        subgid.read_to_string(&mut text)?;
        let s = second_gid(&text, &user.name, uid.as_raw(), gid)
            .ok_or_else(|| unsupported(format!("no usable /etc/subgid range for {}", user.name)))?;
        Ok(Self { helper, gid, s })
    }

    /// The parent's `ctl` end must have SO_PASSCRED before A starts
    /// (`listen`): only A's own request, kernel-checked, is accepted.
    pub(crate) fn listen(ctl: &UnixStream) -> io::Result<()> {
        passcred(ctl.as_raw_fd(), true)
    }

    /// Answers A's one request: maps `child`, its own unreaped child A. A
    /// refused request or a failed map is `GroupsDrop` (S300); a launcher
    /// that ends or times out before its request is a plain failure.
    pub(crate) fn serve(&self, ctl: &UnixStream, child: u32) -> io::Result<()> {
        let pid = request(ctl.as_raw_fd(), child)?;
        self.map(pid).map_err(super::failed)?;
        let reply = frame::GIDMAP_DONE;
        if unsafe {
            libc::send(
                ctl.as_raw_fd(),
                reply.as_ptr().cast(),
                reply.len(),
                libc::MSG_NOSIGNAL,
            )
        } != reply.len() as isize
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    fn args(&self, pid: u32) -> [String; 7] {
        let (g, s) = (self.gid.to_string(), self.s.to_string());
        [
            pid.to_string(),
            g.clone(),
            g,
            "1".into(),
            s.clone(),
            s,
            "1".into(),
        ]
    }

    fn command(&self, pid: u32) -> Command {
        let mut cmd = Command::new(format!("/proc/self/fd/{}", self.helper.as_raw_fd()));
        cmd.arg0("newgidmap")
            .args(self.args(pid))
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        cmd
    }

    /// The helper on `pid`, then the map read back.
    fn map(&self, pid: u32) -> io::Result<()> {
        let mut helper = self.command(pid).spawn()?;
        let status = settle(&mut helper, DEADLINE);
        if let Some(pipe) = helper.stderr.take() {
            let said = held(OwnedFd::from(pipe));
            let said = String::from_utf8_lossy(&said);
            if !said.trim().is_empty() {
                let _ = writeln!(
                    io::stderr(),
                    "iii jail: newgidmap: {}",
                    said.trim().replace('\n', " / ")
                );
            }
        }
        let status = status?;
        if !status.success() {
            return Err(unsupported(format!("newgidmap {status}")));
        }
        let gid_map = std::fs::read_to_string(format!("/proc/{pid}/gid_map"))?;
        let setgroups = std::fs::read_to_string(format!("/proc/{pid}/setgroups"))?;
        if !self.read_back(&gid_map, &setgroups) {
            return Err(unsupported(format!(
                "the group map read back is not the plan: {:?}, setgroups {:?}",
                gid_map.trim(),
                setgroups.trim()
            )));
        }
        Ok(())
    }

    /// Exactly the two planned lines, in order, and `setgroups` `allow`.
    fn read_back(&self, gid_map: &str, setgroups: &str) -> bool {
        let lines: Vec<Option<Vec<u32>>> = gid_map
            .lines()
            .map(|l| l.split_whitespace().map(|w| w.parse().ok()).collect())
            .collect();
        let (g, s) = (self.gid, self.s);
        lines == [Some(vec![g, g, 1]), Some(vec![s, s, 1])] && setgroups == "allow\n"
    }
}

/// The helper process, as [`settle`] uses it. A test fakes it.
trait Helper {
    fn try_wait(&mut self) -> io::Result<Option<ExitStatus>>;
    fn kill(&mut self) -> io::Result<()>;
    fn wait(&mut self) -> io::Result<ExitStatus>;
}
impl Helper for Child {
    fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        Child::try_wait(self)
    }
    fn kill(&mut self) -> io::Result<()> {
        Child::kill(self)
    }
    fn wait(&mut self) -> io::Result<ExitStatus> {
        Child::wait(self)
    }
}

/// The helper's exit status within `deadline`. On a timeout or a wait
/// error it is killed and reaped before the error returns: none leaks.
/// ECHILD: another waiter reaped it, and its pid may be reused: no kill.
fn settle(helper: &mut impl Helper, deadline: Duration) -> io::Result<ExitStatus> {
    let start = Instant::now();
    let error = loop {
        match helper.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) if start.elapsed() <= deadline => {
                std::thread::sleep(Duration::from_millis(10))
            }
            Ok(None) => {
                break unsupported(format!(
                    "newgidmap did not finish in {} s",
                    deadline.as_secs()
                ));
            }
            Err(e) if e.raw_os_error() == Some(libc::ECHILD) => return Err(e),
            Err(e) => break e,
        }
    };
    let _ = helper.kill();
    let _ = helper.wait();
    Err(error)
}

/// What a pipe holds now, at most `SAID` bytes, never waiting for a writer.
fn held(pipe: OwnedFd) -> Vec<u8> {
    let mut said = Vec::new();
    let _ = nix::fcntl::fcntl(&pipe, nix::fcntl::FcntlArg::F_SETFL(OFlag::O_NONBLOCK));
    let _ = File::from(pipe).take(SAID as u64).read_to_end(&mut said);
    said
}

/// `path` (absolute) opened from `root` one name at a time, with no symlink
/// or magic link; `root` and every folder on the way owned by `owner` and
/// not group- or other-writable. The last name opens with `last`.
fn walk(root: &File, path: &Path, last: OFlag, owner: u32) -> io::Result<(File, Metadata)> {
    let dir_ok = |m: &Metadata| root_only(m.is_dir(), m.uid(), m.mode(), owner);
    if !dir_ok(&root.metadata()?) {
        return Err(unsupported("/ is writable by others than root"));
    }
    let names: Vec<_> = path
        .strip_prefix("/")
        .map_err(io::Error::other)?
        .iter()
        .collect();
    let mut dir = root.try_clone()?;
    for (i, name) in names.iter().enumerate() {
        let end = i + 1 == names.len();
        let flags = if end {
            last
        } else {
            OFlag::O_PATH | OFlag::O_DIRECTORY
        };
        let next: File = openat2(
            &dir,
            *name,
            OpenHow::new()
                .flags(flags | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC)
                .resolve(ResolveFlag::RESOLVE_NO_SYMLINKS | ResolveFlag::RESOLVE_NO_MAGICLINKS),
        )
        .map_err(|e| io::Error::other(format!("{}: {e}", path.display())))?
        .into();
        let m = next.metadata()?;
        if end {
            return Ok((next, m));
        }
        if !dir_ok(&m) {
            return Err(unsupported(format!(
                "a folder above {} is writable by others than root",
                path.display()
            )));
        }
        dir = next;
    }
    Err(unsupported("empty path"))
}

/// newgidmap maps only the caller's passwd primary gid, and cannot run
/// under `no_new_privs` (NNP is checked before this).
fn caller_ok(gid: u32, passwd_gid: Option<u32>) -> Result<(), &'static str> {
    match passwd_gid {
        None => Err("the adapter's uid has no passwd entry"),
        Some(g) if g != gid => Err("the adapter's group is not its passwd primary group"),
        Some(_) => Ok(()),
    }
}

/// Of the right kind, owned by `owner` (root), and no group or other write.
fn root_only(kind: bool, uid: u32, mode: u32, owner: u32) -> bool {
    kind && uid == owner && mode & 0o022 == 0
}
/// The helper: a regular root-owned set-user-ID file only root can write.
fn helper_ok(file: bool, uid: u32, mode: u32, owner: u32) -> bool {
    root_only(file, uid, mode, owner) && mode & 0o4000 != 0
}

/// The first id of this user's first usable `/etc/subgid` range (by name or
/// by uid) that is neither `gid` nor 0.
fn second_gid(subgid: &str, name: &str, uid: u32, gid: u32) -> Option<u32> {
    let number = |s: &str| {
        (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
            .then(|| s.parse::<u32>().ok())
            .flatten()
    };
    let uid = uid.to_string();
    subgid.lines().find_map(|line| {
        let [owner, start, count] = line.split(':').collect::<Vec<_>>()[..] else {
            return None;
        };
        if owner != name && owner != uid {
            return None;
        }
        let (start, count) = (number(start)?, number(count)?);
        // u32::MAX is no gid.
        let end = u32::try_from(u64::from(start) + u64::from(count)).ok()?;
        (start..end).find(|&g| g != gid && g != 0)
    })
}

fn passcred(fd: RawFd, on: bool) -> io::Result<()> {
    let on = libc::c_int::from(on);
    if unsafe {
        libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_PASSCRED,
            (&on as *const libc::c_int).cast(),
            size_of::<libc::c_int>() as libc::socklen_t,
        )
    } < 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// A's request ([`accept`]), then SO_PASSCRED off: with it on, the kernel
/// puts credentials first in the TAP frame's control data, and the TAP
/// descriptor no longer fits `recv_ctl`'s buffer.
fn request(ctl: RawFd, child: u32) -> io::Result<u32> {
    let pid = accept(ctl, child)?;
    passcred(ctl, false)?;
    Ok(pid)
}

/// The sender is `child` itself (the kernel's pid) with this process's uid.
fn sender_ok(sender: Option<libc::ucred>, child: u32, euid: u32) -> bool {
    sender.is_some_and(|c| c.pid > 0 && c.pid as u32 == child && c.uid == euid)
}

/// A's request: exactly `GIDMAP`, no descriptor, and sent by `child`
/// itself (the kernel's SCM_CREDENTIALS pid) with this process's uid.
/// Returns that pid: the helper maps no other. A refused request is
/// `GroupsDrop`; an end or a timeout before it is a plain error.
fn accept(ctl: RawFd, child: u32) -> io::Result<u32> {
    let refused =
        |why: &str| super::failed(unsupported(format!("refused group map request: {why}")));
    let mut data = [0u8; 64];
    let mut iov = libc::iovec {
        iov_base: data.as_mut_ptr().cast(),
        iov_len: data.len(),
    };
    let space = unsafe {
        libc::CMSG_SPACE(size_of::<libc::ucred>() as u32)
            + libc::CMSG_SPACE(4 * size_of::<RawFd>() as u32)
    } as usize;
    let mut control = vec![0u64; space.div_ceil(8)];
    let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;
    msg.msg_control = control.as_mut_ptr().cast();
    msg.msg_controllen = space as _;
    let n = loop {
        let n = unsafe { libc::recvmsg(ctl, &mut msg, libc::MSG_CMSG_CLOEXEC) };
        if n < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
            continue;
        }
        break n;
    };
    if n < 0 {
        let e = io::Error::last_os_error();
        return Err(unsupported(format!(
            "no group map request from the launcher: {e}"
        )));
    }
    let (mut sender, mut fds) = (None, false);
    let mut cmsg = unsafe { libc::CMSG_FIRSTHDR(&msg) };
    while !cmsg.is_null() {
        let (level, kind, len) =
            unsafe { ((*cmsg).cmsg_level, (*cmsg).cmsg_type, (*cmsg).cmsg_len) };
        let body = len.saturating_sub(unsafe { libc::CMSG_LEN(0) } as usize);
        if level == libc::SOL_SOCKET && kind == libc::SCM_CREDENTIALS {
            sender = Some(unsafe {
                std::ptr::read_unaligned(libc::CMSG_DATA(cmsg).cast::<libc::ucred>())
            });
        } else if level == libc::SOL_SOCKET && kind == libc::SCM_RIGHTS {
            fds = true;
            for i in 0..body / size_of::<RawFd>() {
                let fd = unsafe {
                    std::ptr::read_unaligned(libc::CMSG_DATA(cmsg).cast::<RawFd>().add(i))
                };
                drop(unsafe { OwnedFd::from_raw_fd(fd) });
            }
        }
        cmsg = unsafe { libc::CMSG_NXTHDR(&msg, cmsg) };
    }
    if n == 0 {
        return Err(unsupported(
            "the launcher closed its channel before its group map request",
        ));
    }
    if msg.msg_flags & (libc::MSG_CTRUNC | libc::MSG_TRUNC) != 0 || fds {
        return Err(refused("unexpected descriptor or size"));
    }
    if data.get(..n as usize) != Some(frame::GIDMAP) {
        return Err(refused("not the group map frame"));
    }
    if !sender_ok(sender, child, unsafe { libc::geteuid() }) {
        return Err(refused("not sent by the launcher this boot owner started"));
    }
    Ok(child)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    fn plan(gid: u32, s: u32) -> Plan {
        Plan {
            helper: File::open("/").unwrap(),
            gid,
            s,
        }
    }

    #[test]
    fn the_helper_is_a_fixed_path_never_a_path_lookup() {
        assert_eq!(HELPER, "/usr/bin/newgidmap");
        assert_eq!(SUBGID, "/etc/subgid");
        let p = plan(1000, 100_000);
        let cmd = p.command(4242);
        assert_eq!(
            cmd.get_program().to_str().unwrap(),
            format!("/proc/self/fd/{}", p.helper.as_raw_fd())
        );
        let args: Vec<_> = cmd.get_args().map(|a| a.to_str().unwrap()).collect();
        assert_eq!(args, ["4242", "1000", "1000", "1", "100000", "100000", "1"]);
        // No inherited environment, and only stderr is kept.
        assert!(format!("{cmd:?}").starts_with("env -i "), "{cmd:?}");
        let debug = format!("{cmd:#?}").replace([' ', '\n'], "");
        for io in [
            "stdin:Some(Null,)",
            "stdout:Some(Null,)",
            "stderr:Some(MakePipe,)",
        ] {
            assert!(debug.contains(io), "{io}: {debug}");
        }
    }

    /// No passwd entry, or a gid that is not the passwd primary gid, fails.
    #[test]
    fn the_caller_must_hold_its_passwd_primary_gid() {
        assert_eq!(caller_ok(1000, Some(1000)), Ok(()));
        assert!(caller_ok(1000, Some(1001)).is_err());
        assert!(caller_ok(1000, Some(0)).is_err());
        assert!(caller_ok(1000, None).is_err());
    }

    /// Only the child's own pid, never 0 or negative, with this uid.
    #[test]
    fn the_sender_is_the_child_with_this_uid() {
        let cred = |pid, uid| Some(libc::ucred { pid, uid, gid: 7 });
        for (sender, ok) in [
            (cred(4242, 1000), true),
            (cred(4243, 1000), false),
            (cred(4242, 1001), false),
            (cred(4242, 0), false),
            (cred(0, 1000), false),
            (cred(-4242, 1000), false),
            (cred(-1, 1000), false),
            (None, false),
        ] {
            assert_eq!(sender_ok(sender, 4242, 1000), ok, "{sender:?}");
        }
        assert!(!sender_ok(cred(0, 1000), 0, 1000));
    }

    struct Fake {
        waits: Vec<io::Result<Option<ExitStatus>>>,
        calls: Vec<&'static str>,
    }
    impl Helper for Fake {
        fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
            self.calls.push("try_wait");
            self.waits.remove(0)
        }
        fn kill(&mut self) -> io::Result<()> {
            self.calls.push("kill");
            Ok(())
        }
        fn wait(&mut self) -> io::Result<ExitStatus> {
            self.calls.push("wait");
            Ok(std::os::unix::process::ExitStatusExt::from_raw(9))
        }
    }

    /// A wait error or the deadline kills and reaps the helper; an exit does not.
    #[test]
    fn a_helper_that_fails_to_settle_is_killed_and_reaped() {
        use std::os::unix::process::ExitStatusExt;
        let fake = |waits| Fake {
            waits,
            calls: vec![],
        };
        let mut done = fake(vec![Ok(None), Ok(Some(ExitStatus::from_raw(0)))]);
        assert!(settle(&mut done, DEADLINE).unwrap().success());
        assert_eq!(done.calls, ["try_wait", "try_wait"]);
        let mut broken = fake(vec![
            Ok(None),
            Err(io::Error::from_raw_os_error(libc::EINVAL)),
        ]);
        let e = settle(&mut broken, DEADLINE).unwrap_err();
        assert_eq!(e.raw_os_error(), Some(libc::EINVAL));
        assert_eq!(broken.calls, ["try_wait", "try_wait", "kill", "wait"]);
        // Already reaped by another waiter: its pid may be reused, so no kill.
        let mut gone = fake(vec![
            Ok(None),
            Err(io::Error::from_raw_os_error(libc::ECHILD)),
        ]);
        let e = settle(&mut gone, DEADLINE).unwrap_err();
        assert_eq!(e.raw_os_error(), Some(libc::ECHILD));
        assert_eq!(gone.calls, ["try_wait", "try_wait"]);
        let mut slow = fake(vec![Ok(None)]);
        assert!(settle(&mut slow, Duration::ZERO).is_err());
        assert_eq!(slow.calls, ["try_wait", "kill", "wait"]);
        // A real child past its deadline is gone after `settle`.
        let mut child = Command::new("sleep").arg("30").spawn().unwrap();
        assert!(settle(&mut child, Duration::from_millis(20)).is_err());
        let pid = child.id() as libc::pid_t;
        let gone = unsafe { libc::waitpid(pid, std::ptr::null_mut(), libc::WNOHANG) };
        assert_eq!(gone, -1, "the helper was reaped");
    }

    /// Root-owned, set-user-ID, no group or other write, a regular file.
    #[test]
    fn the_helper_predicate_over_modes_and_owners() {
        for (file, uid, mode, ok) in [
            (true, 0, 0o104755, true),
            (true, 0, 0o104711, true),
            (true, 0, 0o104555, true),
            (true, 0, 0o100755, false),
            (true, 0, 0o102755, false),
            (true, 0, 0o104775, false),
            (true, 0, 0o104757, false),
            (true, 0, 0o104777, false),
            (true, 1000, 0o104755, false),
            (true, 1, 0o104755, false),
            (false, 0, 0o104755, false),
        ] {
            assert_eq!(helper_ok(file, uid, mode, 0), ok, "{file} {uid} {mode:o}");
        }
        for (dir, uid, mode, ok) in [
            (true, 0, 0o40755, true),
            (true, 0, 0o40555, true),
            (true, 0, 0o41777, false),
            (true, 0, 0o40775, false),
            (true, 0, 0o40757, false),
            (true, 1000, 0o40755, false),
            (false, 0, 0o40755, false),
        ] {
            assert_eq!(root_only(dir, uid, mode, 0), ok, "{dir} {uid} {mode:o}");
        }
        // /etc/subgid: a regular file that only root can write.
        for (file, uid, mode, ok) in [
            (true, 0, 0o100644, true),
            (true, 0, 0o100600, true),
            (true, 0, 0o100664, false),
            (true, 0, 0o100646, false),
            (true, 1000, 0o100644, false),
            (false, 0, 0o100644, false),
        ] {
            assert_eq!(root_only(file, uid, mode, 0), ok, "{file} {uid} {mode:o}");
        }
    }

    /// No symlink on the way, not even the last name, and no writable folder.
    #[test]
    fn the_walk_refuses_a_link_and_a_writable_folder() {
        let me = nix::unistd::getuid().as_raw();
        let top = tempfile::tempdir().unwrap();
        let mode = |p: &Path, m| std::fs::set_permissions(p, std::fs::Permissions::from_mode(m));
        mode(top.path(), 0o755).unwrap();
        let bin = top.path().join("usr/bin");
        std::fs::create_dir_all(&bin).unwrap();
        mode(&top.path().join("usr"), 0o755).unwrap();
        mode(&bin, 0o755).unwrap();
        std::fs::write(bin.join("newgidmap"), "x").unwrap();
        mode(&bin.join("newgidmap"), 0o4755).unwrap();
        symlink("newgidmap", bin.join("link")).unwrap();
        symlink("usr", top.path().join("lnk")).unwrap();
        let root = File::open(top.path()).unwrap();
        let open = |p: &str| walk(&root, Path::new(p), OFlag::O_PATH, me).map(|(_, m)| m);
        let m = open("/usr/bin/newgidmap").unwrap();
        assert!(helper_ok(m.is_file(), m.uid(), m.mode(), me));
        // A trailing link opens as itself (O_PATH | O_NOFOLLOW): not a file.
        let link = open("/usr/bin/link").unwrap();
        assert!(!helper_ok(link.is_file(), link.uid(), link.mode(), me));
        assert!(open("/lnk/bin/newgidmap").is_err());
        assert!(walk(&root, Path::new("usr/bin/newgidmap"), OFlag::O_PATH, me).is_err());
        assert!(open("/usr/bin/newgidmap").is_ok());
        mode(&bin, 0o775).unwrap();
        assert!(open("/usr/bin/newgidmap").is_err());
        mode(&bin, 0o755).unwrap();
        mode(top.path(), 0o757).unwrap();
        assert!(open("/usr/bin/newgidmap").is_err());
        // Another owner, as for every path on this host but root's.
        mode(top.path(), 0o755).unwrap();
        assert!(
            walk(
                &root,
                Path::new("/usr/bin/newgidmap"),
                OFlag::O_PATH,
                me + 1
            )
            .is_err()
        );
    }

    /// By name or by uid; skip `gid` and 0; no overflow; bad lines skipped.
    #[test]
    fn the_second_range_is_the_users_first_usable_subgid_id() {
        let pick = |text: &str, gid| second_gid(text, "ana", 1000, gid);
        assert_eq!(pick("ana:100000:65536\n", 1000), Some(100_000));
        assert_eq!(pick("1000:200000:65536\n", 1000), Some(200_000));
        assert_eq!(
            pick("bob:1:9\nana:300000:1\nana:5:5\n", 1000),
            Some(300_000)
        );
        // `gid` itself, and 0, are skipped inside a range.
        assert_eq!(pick("ana:1000:2\n", 1000), Some(1001));
        assert_eq!(pick("ana:1000:1\nana:7:1\n", 1000), Some(7));
        assert_eq!(pick("ana:0:2\n", 1000), Some(1));
        assert_eq!(pick("ana:0:1\n", 1000), None);
        for bad in [
            "",
            "\n\n",
            "bob:100000:65536",
            "ana:100000:0",
            "ana:100000",
            "ana:100000:65536:9",
            "ana:x:1",
            "ana:+5:1",
            "ana: 5:1",
            "ana:5:-1",
            "anabel:100000:65536",
            "10000:100000:65536",
            "ana:4294967295:1",
            "ana:4294967290:6",
            "ana:4294967296:1",
            " ana:100000:65536",
        ] {
            assert_eq!(pick(bad, 1000), None, "{bad:?}");
        }
        assert_eq!(pick("ana:4294967290:5\n", 1000), Some(4_294_967_290));
    }

    /// Exactly the two planned lines, in order, and `allow`.
    #[test]
    fn the_read_back_must_be_exactly_the_plan() {
        let p = plan(1000, 100_000);
        let map = "      1000       1000          1\n    100000     100000          1\n";
        assert!(p.read_back(map, "allow\n"));
        for (gid_map, setgroups) in [
            (map, "deny\n"),
            (map, "allow"),
            ("      1000       1000          1\n", "allow\n"),
            (
                "    100000     100000          1\n      1000       1000          1\n",
                "allow\n",
            ),
            (
                &format!("{map}         0          0          1\n"),
                "allow\n",
            ),
            (
                "      1000       1000          1\n    100000     100000          2\n",
                "allow\n",
            ),
            (
                "      1000       1001          1\n    100000     100000          1\n",
                "allow\n",
            ),
            (
                "      1000       1000          1\n    100000     100000          1 x\n",
                "allow\n",
            ),
            ("", "allow\n"),
        ] {
            assert!(
                !p.read_back(gid_map, setgroups),
                "{gid_map:?} {setgroups:?}"
            );
        }
    }

    fn pair() -> (UnixStream, UnixStream) {
        let (a, b) = crate::cli::jail_boot::seqpacket_pair().unwrap();
        let (a, b) = (UnixStream::from(a), UnixStream::from(b));
        a.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        Plan::listen(&a).unwrap();
        (a, b)
    }
    fn send(to: &UnixStream, data: &[u8], fd: Option<RawFd>) {
        let space = unsafe { libc::CMSG_SPACE(size_of::<RawFd>() as u32) } as usize;
        let mut control = vec![0u64; space.div_ceil(8)];
        let mut iov = libc::iovec {
            iov_base: data.as_ptr() as *mut _,
            iov_len: data.len(),
        };
        let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        if let Some(fd) = fd {
            msg.msg_control = control.as_mut_ptr().cast();
            msg.msg_controllen = space as _;
            unsafe {
                let c = libc::CMSG_FIRSTHDR(&msg);
                (*c).cmsg_level = libc::SOL_SOCKET;
                (*c).cmsg_type = libc::SCM_RIGHTS;
                (*c).cmsg_len = libc::CMSG_LEN(size_of::<RawFd>() as u32) as _;
                std::ptr::write_unaligned(libc::CMSG_DATA(c).cast::<RawFd>(), fd);
            }
        }
        assert!(unsafe { libc::sendmsg(to.as_raw_fd(), &msg, 0) } >= 0);
    }

    /// Only the exact frame, with no descriptor, from the child itself: the
    /// kernel names the sender's pid, so no other process can be mapped.
    #[test]
    fn the_parent_maps_only_its_own_child_on_its_exact_request() {
        let me = std::process::id();
        let (parent, a) = pair();
        send(&a, frame::GIDMAP, None);
        assert_eq!(accept(parent.as_raw_fd(), me).unwrap(), me);
        // The same request from another process than the child.
        send(&a, frame::GIDMAP, None);
        assert!(accept(parent.as_raw_fd(), me + 1).is_err());
        // A forked child's request names that child, not this process.
        let pid = unsafe { libc::fork() };
        if pid == 0 {
            let frame = frame::GIDMAP;
            let n = unsafe { libc::send(a.as_raw_fd(), frame.as_ptr().cast(), frame.len(), 0) };
            unsafe { libc::_exit(i32::from(n < 0)) }
        }
        assert!(accept(parent.as_raw_fd(), me).is_err());
        unsafe { libc::waitpid(pid, std::ptr::null_mut(), 0) };
        send(&a, frame::GIDMAP, None);
        assert!(accept(parent.as_raw_fd(), pid as u32).is_err());
        let wrongs: [&[u8]; 4] = [
            frame::TAP,
            frame::GIDMAP_DONE,
            b"iii-jail/gidmap/1\n",
            b"iii-jail/gidmap/",
        ];
        for wrong in wrongs {
            send(&a, wrong, None);
            assert!(accept(parent.as_raw_fd(), me).is_err(), "{wrong:?}");
        }
        let (r, _w) = std::io::pipe().unwrap();
        send(&a, frame::GIDMAP, Some(r.as_raw_fd()));
        assert!(accept(parent.as_raw_fd(), me).is_err());
        drop(a);
        assert!(accept(parent.as_raw_fd(), me).is_err());
        // Without SO_PASSCRED there is no sender: refused.
        let (parent, a) = pair();
        passcred(parent.as_raw_fd(), false).unwrap();
        send(&a, frame::GIDMAP, None);
        assert!(accept(parent.as_raw_fd(), me).is_err());
    }

    /// A refused request and a failed map are `GroupsDrop` (S300); a launcher
    /// that ends or times out before its request is a plain failure.
    #[test]
    fn only_a_refused_request_or_a_failed_map_is_a_groups_drop() {
        use super::super::is_failed;
        let me = std::process::id();
        let (parent, a) = pair();
        let refused = |parent: &UnixStream| {
            let e = accept(parent.as_raw_fd(), me).unwrap_err();
            assert!(is_failed(&e), "{e}");
        };
        send(&a, frame::GIDMAP, None);
        let e = accept(parent.as_raw_fd(), me + 1).unwrap_err();
        assert!(is_failed(&e), "another sender");
        send(&a, frame::TAP, None);
        refused(&parent);
        let (r, _w) = std::io::pipe().unwrap();
        send(&a, frame::GIDMAP, Some(r.as_raw_fd()));
        refused(&parent);
        // No request in time, then the launcher's end: plain failures.
        parent
            .set_read_timeout(Some(Duration::from_millis(20)))
            .unwrap();
        let e = accept(parent.as_raw_fd(), me).unwrap_err();
        assert!(!is_failed(&e), "timeout: {e}");
        drop(a);
        let e = accept(parent.as_raw_fd(), me).unwrap_err();
        assert!(!is_failed(&e), "end: {e}");
        // A helper that cannot run fails the map: typed.
        let (parent, a) = pair();
        send(&a, frame::GIDMAP, None);
        let e = plan(1000, 100_000).serve(&parent, me).unwrap_err();
        assert!(is_failed(&e), "{e}");
        drop(a);
        let e = plan(1000, 100_000).serve(&parent, me).unwrap_err();
        assert!(!is_failed(&e), "{e}");
    }

    /// After the request, SO_PASSCRED is off: the TAP frame's descriptor
    /// reaches `recv_ctl` (with it on, the credentials fill its buffer).
    #[test]
    fn the_tap_descriptor_arrives_after_the_request() {
        let me = std::process::id();
        let (parent, a) = pair();
        send(&a, frame::GIDMAP, None);
        assert_eq!(request(parent.as_raw_fd(), me).unwrap(), me);
        let (r, _w) = std::io::pipe().unwrap();
        send(&a, frame::TAP, Some(r.as_raw_fd()));
        let (tag, fd) = crate::cli::jail_boot::recv_ctl(parent.as_raw_fd())
            .unwrap()
            .unwrap();
        assert_eq!(tag, frame::TAP);
        let fd = fd.expect("the TAP descriptor");
        let st = nix::sys::stat::fstat(&fd).unwrap();
        assert_eq!(st.st_ino, nix::sys::stat::fstat(&r).unwrap().st_ino);
    }

    /// The real helper on a forked child: it unshares its user namespace,
    /// the plan maps it and reads the map back, `setgroups(1, [gid])`
    /// leaves the gid alone, and the jail's nested `deny` map is written.
    /// Skips without uidmap, a subgid range or a second group (CI proves it).
    /// The child does not exec, so the test runs alone in its own process
    /// (no other test holds a lock or a descriptor at the fork), and every
    /// wait has a deadline: a stuck child fails the test, never hangs it.
    #[test]
    fn the_real_helper_maps_a_child_that_then_drops_its_groups() {
        let path = format!(
            "{}::the_real_helper_maps_a_child_that_then_drops_its_groups",
            module_path!()
        );
        if !crate::cli::test_support::alone_within(&path, Duration::from_secs(60)) {
            return;
        }
        let gid = nix::unistd::getgid().as_raw();
        let groups = nix::unistd::getgroups().unwrap();
        if groups.iter().all(|g| g.as_raw() == gid) {
            eprintln!("[skip] no second group");
            return;
        }
        let plan = match Plan::prepare() {
            Ok(plan) => plan,
            Err(e) => {
                eprintln!("[skip] no usable newgidmap plan: {e}");
                return;
            }
        };
        let uid = nix::unistd::getuid().as_raw();
        let (mut ready_r, ready_w) = std::io::pipe().unwrap();
        let (go_r, mut go_w) = std::io::pipe().unwrap();
        let maps = [
            ("/proc/self/setgroups", "deny".to_string()),
            ("/proc/self/uid_map", format!("0 {uid} 1")),
            ("/proc/self/gid_map", format!("0 {gid} 1")),
        ];
        let own_uid = format!("{uid} {uid} 1");
        let deadline = Instant::now() + Duration::from_secs(30);
        let parent = unsafe { libc::getpid() };
        let pid = unsafe { libc::fork() };
        assert!(pid >= 0);
        if pid == 0 {
            let code = (|| unsafe {
                // It dies with this process if the outer deadline kills it.
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0
                    || libc::getppid() != parent
                {
                    return 14;
                }
                drop(go_w);
                drop(ready_r);
                if libc::unshare(libc::CLONE_NEWUSER) != 0
                    || std::fs::write("/proc/self/uid_map", &own_uid).is_err()
                {
                    return 77;
                }
                if (&ready_w).write_all(b"u").is_err() || (&go_r).read_exact(&mut [0]).is_err() {
                    return 10;
                }
                if libc::setgroups(1, &gid) != 0 {
                    return 11;
                }
                let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
                let alone = status.lines().any(|l| {
                    l.strip_prefix("Groups:")
                        .is_some_and(|v| v.split_whitespace().eq([gid.to_string().as_str()]))
                });
                if !alone {
                    return 12;
                }
                if libc::unshare(libc::CLONE_NEWUSER) != 0
                    || maps.iter().any(|(f, t)| std::fs::write(f, t).is_err())
                {
                    return 13;
                }
                0
            })();
            unsafe { libc::_exit(code) }
        }
        drop(ready_w);
        drop(go_r);
        let mut byte = [0];
        let ready = readable(&ready_r, deadline) && ready_r.read(&mut byte).unwrap_or(0) == 1;
        let mapped = ready.then(|| plan.map(pid as u32));
        if ready {
            let _ = go_w.write_all(b"g");
        }
        drop(go_w);
        let mut status = 0;
        let reaped = loop {
            let reaped = unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) };
            if reaped != 0 {
                break reaped;
            }
            if Instant::now() >= deadline {
                unsafe {
                    libc::kill(pid, libc::SIGKILL);
                    libc::waitpid(pid, &mut status, 0);
                }
                panic!("the forked child did not end in 30 s: killed and reaped");
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(reaped, pid);
        assert!(libc::WIFEXITED(status));
        if libc::WEXITSTATUS(status) == 77 {
            eprintln!("[skip] no user namespace here");
            return;
        }
        mapped.unwrap().unwrap();
        assert_eq!(libc::WEXITSTATUS(status), 0);
    }

    /// Whether `fd` can be read before `by`.
    fn readable(fd: &impl AsRawFd, by: Instant) -> bool {
        loop {
            let left = by.saturating_duration_since(Instant::now()).as_millis();
            let mut p = libc::pollfd {
                fd: fd.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            let n = unsafe { libc::poll(&mut p, 1, left.min(i32::MAX as u128) as i32) };
            if n >= 0 || io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
                return n == 1;
            }
        }
    }
}
