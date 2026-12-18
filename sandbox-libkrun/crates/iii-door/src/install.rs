//! `install` and `uninstall` (root only; design sections 4, 12; review M4,
//! M5, D1, L5).
//!
//! ```text
//! install:
//!   euid == 0, else InstallNotRoot
//!   inputs (only when an option needs one): one child, dropped fully to SUDO_USER
//!           (getpwnam: initgroups, setresgid, setresuid, then dumpable 0 and PDEATHSIG again),
//!           reads --trust-key files, --trust-build files (sha256), --trust-dev-key (reads or creates);
//!           sends only 64-hex lines to root over a pipe. Without SUDO_USER (or SUDO_USER=root):
//!           --trust-dev-key is refused; --trust-key/--trust-build are read by root itself, and only
//!           when check_root_path passes on them (root-owned file and folders).
//!           Every open: O_NOFOLLOW|O_NONBLOCK|O_CLOEXEC, regular file, size cap.
//!   before any write: the trust text parses; /proc/self/exe is an ELF without a program
//!           interpreter (the profile's exec is not secure: a dynamic door would load LD_PRELOAD);
//!           the profile folder is safe; AppArmor on: the folder and APPARMOR_PARSER exist
//!   INSTALL_DIR: mkdir, then chown root:root and chmod 0755 explicitly; refuse if a parent is unsafe
//!   copy /proc/self/exe -> INSTALLED (temp file in INSTALL_DIR, fchmod 0711, fsync, rename)
//!   write TRUST_FILE (temp + rename, 0644): REPLACES the old file; print every old line not in the new one
//!   AppArmor on: write PROFILE_PATH (0644, PROFILE_TEXT), APPARMOR_PARSER -r with an empty env
//!   V1_COPIES: unload each loaded profile, then remove its profile file and its copy
//!   print one line per action
//! uninstall:
//!   euid == 0; both folders pass the install's folder check (absent is fine); unload and remove
//!   the iii-door profile, remove INSTALLED and TRUST_FILE, then the V1_COPIES (unlinkat in the folder)
//! ```
//!
//! Both are idempotent. Neither runs entry checks: root runs them.
//!
//! Every path goes through a [`Host`]: outside tests it is `/` with owner
//! root:root and the real euid; only test builds can make one under a temp
//! folder, owned by the test's own user.

use crate::{
    arch::Arch,
    cli::InstallOptions,
    devkey,
    error::DoorError,
    paths::{self, RootPath},
    role::{ROLES, Role},
    trust::{self, Pin, TrustFile},
};
use std::ffi::{CString, OsStr};
use std::io::{Read as _, Write as _};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

/// Who reads the user's input files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reader {
    /// A child dropped to this user (from `SUDO_USER` and the passwd entry).
    User {
        name: String,
        uid: u32,
        gid: u32,
        home: std::path::PathBuf,
    },
    /// Root itself (no `SUDO_USER`): root-owned paths only.
    Root,
}

/// What the inputs give the trust file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrustInputs {
    /// Public keys, in option order, without repeats.
    pub keys: Vec<[u8; 32]>,
    /// `--trust-build` pins: vmm (x86_64 doors only), then jail.
    pub pins: Vec<Pin>,
}

/// The reader for this `install`.
pub fn reader() -> Result<Reader, DoorError> {
    reader_for(std::env::var_os("SUDO_USER").as_deref(), getpwnam)
}

/// The decision behind [`reader`]: no `SUDO_USER` (or an empty one, or
/// `root`, or a name whose passwd uid is 0) is [`Reader::Root`]; a name
/// without a passwd entry is refused.
fn reader_for(
    sudo_user: Option<&OsStr>,
    lookup: impl Fn(&str) -> Option<Passwd>,
) -> Result<Reader, DoorError> {
    let Some(name) = sudo_user.filter(|n| !n.is_empty() && n.as_bytes() != b"root") else {
        return Ok(Reader::Root);
    };
    let name = name
        .to_str()
        .filter(|n| !n.contains('\0'))
        .ok_or_else(|| DoorError::InstallInput("SUDO_USER is not a user name".into()))?;
    let pw = lookup(name)
        .ok_or_else(|| DoorError::InstallInput(format!("SUDO_USER {name} has no passwd entry")))?;
    if pw.uid == 0 {
        return Ok(Reader::Root);
    }
    Ok(Reader::User {
        name: name.to_string(),
        uid: pw.uid,
        gid: pw.gid,
        home: pw.home,
    })
}

/// A passwd entry.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Passwd {
    uid: u32,
    gid: u32,
    home: PathBuf,
}

fn getpwnam(name: &str) -> Option<Passwd> {
    let name = CString::new(name).ok()?;
    let mut buf = vec![0u8; 16 * 1024];
    // SAFETY: zeroed is a valid passwd; getpwnam_r fills it on success.
    let mut pw: libc::passwd = unsafe { std::mem::zeroed() };
    let mut out: *mut libc::passwd = std::ptr::null_mut();
    // SAFETY: valid buffers for the call; `out` is checked.
    let rc = unsafe {
        libc::getpwnam_r(
            name.as_ptr(),
            &mut pw,
            buf.as_mut_ptr().cast(),
            buf.len(),
            &mut out,
        )
    };
    if rc != 0 || out.is_null() || pw.pw_dir.is_null() {
        return None;
    }
    // SAFETY: pw_dir points into `buf`, NUL-terminated.
    let home = unsafe { std::ffi::CStr::from_ptr(pw.pw_dir) };
    Some(Passwd {
        uid: pw.pw_uid,
        gid: pw.pw_gid,
        home: PathBuf::from(OsStr::from_bytes(home.to_bytes())),
    })
}

/// Read the inputs as `reader` (forked child for [`Reader::User`]).
pub fn read_inputs(reader: &Reader, options: &InstallOptions) -> Result<TrustInputs, DoorError> {
    read_inputs_noted(reader, options, DropIds::Full).map(|(inputs, _)| inputs)
}

/// Whether the child drops its ids. Only tests (not root) skip it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DropIds {
    Full,
    #[cfg(test)]
    Skip,
}

/// [`read_inputs`] and the lines to print about the dev key.
fn read_inputs_noted(
    reader: &Reader,
    options: &InstallOptions,
    drop: DropIds,
) -> Result<(TrustInputs, Vec<String>), DoorError> {
    let arch = Arch::native().ok_or(DoorError::UnsupportedArch)?;
    let lines = match reader {
        Reader::Root => {
            if options.trust_dev_key {
                return Err(DoorError::InstallNoSudoUser);
            }
            gather(options, Owner::Root, None, arch).map_err(DoorError::InstallInput)?
        }
        Reader::User { .. } => read_in_child(reader, options, arch, drop)?,
    };
    let mut inputs = TrustInputs::default();
    let mut notes = Vec::new();
    for line in lines {
        match line {
            Line::Key(public) => {
                if !inputs.keys.contains(&public) {
                    inputs.keys.push(public);
                }
            }
            Line::Pin(pin) => inputs.pins.push(pin),
            Line::Created => {
                if let Reader::User { name, home, .. } = reader {
                    notes.push(format!(
                        "created the dev key {} for {name}",
                        home.join(devkey::DEV_KEY_REL).display()
                    ));
                }
            }
        }
    }
    if options.trust_dev_key
        && let Reader::User { name, home, .. } = reader
    {
        notes.push(format!(
            "trusted the dev key of {name} ({})",
            home.join(devkey::DEV_PUB_REL).display()
        ));
    }
    Ok((inputs, notes))
}

/// One result of the input reader, and its line on the pipe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Line {
    /// `key <64 hex>`
    Key([u8; 32]),
    /// `pin <role> <64 hex>`
    Pin(Pin),
    /// `created`: the dev key was made by this install.
    Created,
}

impl Line {
    fn to_wire(self) -> String {
        match self {
            Line::Key(k) => format!("key {}\n", crate::hex::encode_lower(&k)),
            Line::Pin(p) => format!("{}\n", trust::pin_line(p.role, &p.sha256)),
            Line::Created => "created\n".into(),
        }
    }

    fn from_wire(line: &[u8]) -> Option<Line> {
        let fields: Vec<&[u8]> = line.split(|&c| c == b' ').collect();
        match fields.as_slice() {
            [b"key", k] => crate::hex::decode_lower::<32>(k).map(Line::Key),
            [b"pin", role, sha] => Some(Line::Pin(Pin {
                role: Role::from_name(role)?,
                sha256: crate::hex::decode_lower::<32>(sha)?,
            })),
            [b"created"] => Some(Line::Created),
            _ => None,
        }
    }
}

/// The lines the reader must send, in order, for `options` (`created` may
/// come before the dev key's `key` line).
fn expected(options: &InstallOptions, arch: Arch) -> Vec<Expect> {
    let mut want = vec![Expect::Key; options.trust_keys.len()];
    if options.trust_dev_key {
        want.push(Expect::DevKey);
    }
    if options.trust_build.is_some() {
        want.extend(pin_roles(arch).map(Expect::Pin));
    }
    want
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Expect {
    Key,
    DevKey,
    Pin(Role),
}

/// The roles `--trust-build` pins on a door of `arch`: vmm only on x86_64.
fn pin_roles(arch: Arch) -> impl Iterator<Item = Role> {
    ROLES
        .into_iter()
        .filter(move |r| r.signed_arches().contains(&arch))
}

/// Who must own an input file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Owner {
    /// Root reads: `check_root_path` first (root-owned file and folders).
    Root,
    /// The dropped child reads: the file is the user's or root's.
    User(u32),
}

/// Read every input in the order of [`expected`]. `home` is the user's
/// passwd home (dev key only). Errors are one line of text.
fn gather(
    options: &InstallOptions,
    owner: Owner,
    home: Option<&Path>,
    arch: Arch,
) -> Result<Vec<Line>, String> {
    let mut lines = Vec::new();
    for path in &options.trust_keys {
        let bytes = read_input(path, owner, devkey::KEY_FILE_LEN as u64)?;
        let public = devkey::parse_key_file(&bytes)
            .filter(|k| ed25519_dalek::VerifyingKey::from_bytes(k).is_ok())
            .ok_or_else(|| {
                format!(
                    "{}: not a public key file (64 lowercase hex and LF)",
                    path.display()
                )
            })?;
        lines.push(Line::Key(public));
    }
    if options.trust_dev_key {
        let (Owner::User(uid), Some(home)) = (owner, home) else {
            return Err("--trust-dev-key needs SUDO_USER".into());
        };
        let (public, created) = dev_key(home, uid)?;
        if created {
            lines.push(Line::Created);
        }
        lines.push(Line::Key(public));
    }
    if let Some(folder) = &options.trust_build {
        for role in pin_roles(arch) {
            let path = folder.join(role.payload_file());
            let sha256 = hash_input(&path, owner, arch)?;
            lines.push(Line::Pin(Pin { role, sha256 }));
        }
    }
    Ok(lines)
}

/// Open an input file: `O_RDONLY|O_NOFOLLOW|O_NONBLOCK|O_CLOEXEC`, regular,
/// owned per `owner`, at most `max` bytes. Root first checks the path with
/// `check_root_path` (a relative path is taken from the working folder).
fn open_input(path: &Path, owner: Owner, max: u64) -> Result<(std::fs::File, u64), String> {
    let shown = path.display();
    if owner == Owner::Root {
        let absolute = if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir()
                .map_err(|e| format!("{shown}: {e}"))?
                .join(path)
        };
        paths::check_root_path(&absolute).map_err(|why| {
            format!(
                "{shown}: without SUDO_USER, root reads only root-owned files in root-owned folders ({})",
                root_path_text(why)
            )
        })?;
    }
    let file = open_nofollow(None, path.as_os_str(), libc::O_RDONLY | libc::O_NONBLOCK)
        .map(std::fs::File::from)
        .map_err(|e| format!("{shown}: {e}"))?;
    let (mode, uid, size) = stat(&file).map_err(|e| format!("{shown}: {e}"))?;
    if mode & libc::S_IFMT != libc::S_IFREG {
        return Err(format!("{shown}: not a regular file"));
    }
    let owned = match owner {
        Owner::Root => uid == 0,
        Owner::User(me) => uid == me || uid == 0,
    };
    if !owned {
        return Err(format!("{shown}: owned by another user"));
    }
    if size > max {
        return Err(format!("{shown}: larger than {max} bytes"));
    }
    Ok((file, size))
}

/// The whole content of an input file of at most `max` bytes.
fn read_input(path: &Path, owner: Owner, max: u64) -> Result<Vec<u8>, String> {
    let (file, _) = open_input(path, owner, max)?;
    let mut bytes = Vec::new();
    file.take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if bytes.len() as u64 > max {
        return Err(format!("{}: larger than {max} bytes", path.display()));
    }
    Ok(bytes)
}

/// The SHA-256 the door computes for a build file: `payload::hash` (native
/// ELF, `pread` over `[0, st_size)`).
fn hash_input(path: &Path, owner: Owner, arch: Arch) -> Result<[u8; 32], String> {
    use std::os::fd::AsFd;
    let (file, size) = open_input(path, owner, crate::payload::PAYLOAD_MAX)?;
    crate::payload::hash(file.as_fd(), size, arch).map_err(|e| {
        format!(
            "{}: {}",
            path.display(),
            match e {
                DoorError::NotNativeElf => "not a native ELF executable".to_string(),
                DoorError::PayloadSize => "too small for an ELF executable".to_string(),
                other => other.text(),
            }
        )
    })
}

/// Read or create the dev key of the user running this code (the dropped
/// child): `<home>/.config/iii/dev-key`. Returns the public key and whether
/// it was created. Folders `.config` and `.config/iii` are made 0700 when
/// absent; the key files are opened with `O_NOFOLLOW`.
fn dev_key(home: &Path, uid: u32) -> Result<([u8; 32], bool), String> {
    use std::os::unix::fs::DirBuilderExt;
    let private = home.join(devkey::DEV_KEY_REL);
    let folder = private.parent().expect("dev-key has a folder");
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(folder)
        .map_err(|e| format!("{}: {e}", folder.display()))?;
    let dir = open_nofollow(None, folder.as_os_str(), libc::O_RDONLY | libc::O_DIRECTORY)
        .map_err(|e| format!("{}: {e}", folder.display()))?;
    let key_name = OsStr::new("dev-key");
    let shown = private.display();
    let (mut seed, created) =
        match open_nofollow(Some(&dir), key_name, libc::O_RDONLY | libc::O_NONBLOCK) {
            Ok(fd) => {
                let mut file = std::fs::File::from(fd);
                let (mode, owner, size) = stat(&file).map_err(|e| format!("{shown}: {e}"))?;
                if mode & libc::S_IFMT != libc::S_IFREG {
                    return Err(format!("{shown}: not a regular file"));
                }
                if owner != uid {
                    return Err(format!("{shown}: owned by another user"));
                }
                if mode & 0o077 != 0 {
                    return Err(format!("{shown}: group or other may access it (chmod 600)"));
                }
                if size != devkey::KEY_FILE_LEN as u64 {
                    return Err(format!("{shown}: not a dev key (64 lowercase hex and LF)"));
                }
                let mut bytes = [0u8; devkey::KEY_FILE_LEN];
                file.read_exact(&mut bytes)
                    .map_err(|e| format!("{shown}: {e}"))?;
                let seed = devkey::parse_key_file(&bytes);
                bytes.fill(0);
                (
                    seed.ok_or_else(|| {
                        format!("{shown}: not a dev key (64 lowercase hex and LF)")
                    })?,
                    false,
                )
            }
            Err(e) if e.raw_os_error() == Some(libc::ENOENT) => {
                let seed = random_seed().map_err(|e| format!("random seed: {e}"))?;
                let mut text = devkey::key_file_text(&seed);
                let written = write_new(&dir, key_name, text.as_bytes(), devkey::DEV_KEY_MODE);
                // SAFETY: overwrite the hex seed in place (ASCII stays valid UTF-8).
                unsafe { text.as_bytes_mut().fill(b'0') };
                written.map_err(|e| format!("{shown}: {e}"))?;
                (seed, true)
            }
            Err(e) => return Err(format!("{shown}: {e}")),
        };
    let public = ed25519_dalek::SigningKey::from_bytes(&seed)
        .verifying_key()
        .to_bytes();
    seed.fill(0);
    // The public half beside it (for --trust-key on other machines).
    let pub_name = OsStr::new("dev-key.pub");
    let text = devkey::key_file_text(&public);
    let current = open_nofollow(Some(&dir), pub_name, libc::O_RDONLY | libc::O_NONBLOCK)
        .ok()
        .map(std::fs::File::from)
        .and_then(|f| {
            let mut s = Vec::new();
            f.take(devkey::KEY_FILE_LEN as u64 + 1)
                .read_to_end(&mut s)
                .ok()?;
            Some(s)
        });
    if current.as_deref() != Some(text.as_bytes()) {
        replace_file(&dir, pub_name, text.as_bytes(), devkey::DEV_PUB_MODE, None)
            .map_err(|e| format!("{}: {e}", home.join(devkey::DEV_PUB_REL).display()))?;
    }
    Ok((public, created))
}

fn random_seed() -> std::io::Result<[u8; 32]> {
    let mut seed = [0u8; 32];
    let mut got = 0;
    while got < seed.len() {
        // SAFETY: the slice is valid for its length.
        let n = unsafe {
            libc::syscall(
                libc::SYS_getrandom,
                seed[got..].as_mut_ptr(),
                seed.len() - got,
                0,
            )
        };
        if n < 0 {
            let e = std::io::Error::last_os_error();
            if e.raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            return Err(e);
        }
        got += n as usize;
    }
    Ok(seed)
}

/// [`Reader::User`]: fork a child that drops to the user, reads the inputs
/// and writes [`Line`]s on a pipe; root reads them back strictly.
fn read_in_child(
    reader: &Reader,
    options: &InstallOptions,
    arch: Arch,
    drop: DropIds,
) -> Result<Vec<Line>, DoorError> {
    let Reader::User {
        name,
        uid,
        gid,
        home,
    } = reader
    else {
        unreachable!("only Reader::User forks");
    };
    let failed = |what: &str| DoorError::InstallIo(format!("input reader: {what}"));
    let mut fds = [0; 2];
    // SAFETY: pipe2 writes two descriptors into `fds`.
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return Err(failed("pipe"));
    }
    // SAFETY: two descriptors pipe2 just made.
    let (read_end, write_end) =
        unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
    // SAFETY: getpid has no failure mode.
    let parent = unsafe { libc::getpid() };
    // SAFETY: the door is single-threaded; the child only runs the code below
    // and leaves with _exit.
    let pid = unsafe { libc::fork() };
    if pid < 0 {
        return Err(failed("fork"));
    }
    if pid == 0 {
        drop_fd(read_end);
        let result = (|| {
            // SAFETY: plain prctl.
            unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) };
            if drop == DropIds::Full {
                drop_to(name, *uid, *gid, parent)?;
            }
            gather(options, Owner::User(*uid), Some(home), arch)
        })();
        let (text, code) = match result {
            Ok(lines) => (lines.into_iter().map(Line::to_wire).collect::<String>(), 0),
            Err(e) => (format!("error {}\n", one_line(&e)), 1),
        };
        let mut out = std::fs::File::from(write_end);
        let code = if out.write_all(text.as_bytes()).is_ok() {
            code
        } else {
            1
        };
        // SAFETY: leave the child without running the parent's destructors.
        unsafe { libc::_exit(code) };
    }
    drop_fd(write_end);
    // Read to the end (a cap here could leave the child blocked on a full
    // pipe); the output is bounded by the options.
    let mut text = Vec::new();
    let read = std::fs::File::from(read_end).read_to_end(&mut text);
    let status = wait(pid).map_err(|_| failed("wait"))?;
    read.map_err(|_| failed("read"))?;
    let lines: Vec<&[u8]> = text
        .strip_suffix(b"\n")
        .map(|t| t.split(|&c| c == b'\n').collect())
        .unwrap_or_default();
    if let [error] = lines.as_slice()
        && let Some(why) = error.strip_prefix(b"error ")
    {
        return Err(DoorError::InstallInput(one_line(&String::from_utf8_lossy(
            why,
        ))));
    }
    if status != 0 {
        return Err(failed(&format!("exit status {status}")));
    }
    check_lines(&lines, &expected(options, arch)).ok_or_else(|| failed("unexpected output"))
}

/// Parse the child's lines and check them against `want`, in order.
fn check_lines(lines: &[&[u8]], want: &[Expect]) -> Option<Vec<Line>> {
    let mut parsed = Vec::with_capacity(lines.len());
    let mut want = want.iter();
    for raw in lines {
        let line = Line::from_wire(raw)?;
        match line {
            // `created` only right before the dev key's line.
            Line::Created => {
                if want.clone().next() != Some(&Expect::DevKey)
                    || parsed.last() == Some(&Line::Created)
                {
                    return None;
                }
            }
            Line::Key(_) => {
                if !matches!(want.next(), Some(Expect::Key | Expect::DevKey)) {
                    return None;
                }
            }
            Line::Pin(pin) => {
                if want.next() != Some(&Expect::Pin(pin.role)) {
                    return None;
                }
            }
        }
        parsed.push(line);
    }
    want.next().is_none().then_some(parsed)
}

fn drop_fd(fd: OwnedFd) {
    std::mem::drop(fd);
}

/// The child's drop to the user: supplementary groups, gids, uids, then
/// [`verify_dropped`]. The uid change sets dumpable from `fs.suid_dumpable`
/// and clears the parent-death signal: both are set again at once, so the
/// user's own processes cannot ptrace the reader and it dies with `parent`.
fn drop_to(name: &str, uid: u32, gid: u32, parent: libc::pid_t) -> Result<(), String> {
    let cname = CString::new(name).map_err(|_| "bad user name".to_string())?;
    // SAFETY: plain credential calls; each result is checked.
    unsafe {
        if libc::initgroups(cname.as_ptr(), gid) != 0 {
            return Err(format!("initgroups: {}", std::io::Error::last_os_error()));
        }
        if libc::setresgid(gid, gid, gid) != 0 {
            return Err(format!("setresgid: {}", std::io::Error::last_os_error()));
        }
        if libc::setresuid(uid, uid, uid) != 0 {
            return Err(format!("setresuid: {}", std::io::Error::last_os_error()));
        }
        if libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) != 0
            || libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) != 0
        {
            return Err(format!("prctl: {}", std::io::Error::last_os_error()));
        }
        if libc::getppid() != parent {
            return Err("the door ended".into());
        }
        // Root cannot come back (setgid(0) is a no-op for a gid-0 user).
        if libc::setuid(0) == 0 || (gid != 0 && libc::setgid(0) == 0) {
            return Err("the dropped reader could regain root".into());
        }
    }
    verify_dropped(uid, gid)
}

/// The ids are all `uid`/`gid` and no capability is left (from
/// `/proc/self/status`, not from return values).
fn verify_dropped(uid: u32, gid: u32) -> Result<(), String> {
    let (mut r, mut e, mut s) = (0, 0, 0);
    let (mut gr, mut ge, mut gs) = (0, 0, 0);
    // SAFETY: getres*id write three ids each.
    let ok = unsafe {
        libc::getresuid(&mut r, &mut e, &mut s) == 0
            && libc::getresgid(&mut gr, &mut ge, &mut gs) == 0
    };
    if !ok || [r, e, s] != [uid; 3] || [gr, ge, gs] != [gid; 3] {
        return Err("the reader's ids did not change".into());
    }
    let status = crate::entry::read_status()
        .and_then(|t| crate::entry::ProcStatus::parse(&t))
        .map_err(|_| "cannot read the reader's status".to_string())?;
    if status.uid != [uid; 4] || status.cap_prm != 0 || status.cap_eff != 0 || status.cap_amb != 0 {
        return Err("the reader kept root's ids or capabilities".into());
    }
    Ok(())
}

fn wait(pid: libc::pid_t) -> std::io::Result<i32> {
    let mut status = 0;
    loop {
        // SAFETY: waits for our own child.
        let r = unsafe { libc::waitpid(pid, &mut status, 0) };
        if r == pid {
            break;
        }
        let e = std::io::Error::last_os_error();
        if e.raw_os_error() != Some(libc::EINTR) {
            return Err(e);
        }
    }
    Ok(if libc::WIFEXITED(status) {
        libc::WEXITSTATUS(status)
    } else {
        128 + libc::WTERMSIG(status)
    })
}

/// Printable ASCII only, at most 300 characters.
fn one_line(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_ascii_graphic() || c == ' ' {
                c
            } else {
                '?'
            }
        })
        .take(300)
        .collect()
}

fn root_path_text(why: RootPath) -> &'static str {
    match why {
        RootPath::Absent => "it does not exist",
        RootPath::NotRegular => "not a regular file",
        RootPath::NotRootOwned => "not owned by root",
        RootPath::Writable => "group or other may write it",
        RootPath::SetId => "it has a set-ID bit",
        RootPath::UnsafeFolder => "a folder above it is not root's or is writable",
        RootPath::Unreadable => "it cannot be checked",
    }
}

/// The exact text `install` writes to the trust file: a `#` header line,
/// then one `trust::key_line` per key, then one `trust::pin_line` per pin,
/// each with LF.
pub fn trust_file_text(inputs: &TrustInputs) -> String {
    let mut text =
        String::from("# iii-door trust file: written by `iii-door install`, which replaces it\n");
    for key in &inputs.keys {
        text.push_str(&trust::key_line(key));
        text.push('\n');
    }
    for pin in &inputs.pins {
        text.push_str(&trust::pin_line(pin.role, &pin.sha256));
        text.push('\n');
    }
    text
}

/// `install`. Returns the lines to print.
pub fn install(options: &InstallOptions) -> Result<Vec<String>, DoorError> {
    let host = Host::system();
    host.require_root()?;
    let reader = if needs_input(options) {
        reader()?
    } else {
        Reader::Root
    };
    let (inputs, notes) = read_inputs_noted(&reader, options, DropIds::Full)?;
    let mut lines = install_with(&host, &inputs)?;
    lines.extend(notes);
    Ok(lines)
}

/// Whether an option reads input (and so needs the `SUDO_USER` lookup).
fn needs_input(options: &InstallOptions) -> bool {
    !options.trust_keys.is_empty() || options.trust_build.is_some() || options.trust_dev_key
}

/// `uninstall`. Returns the lines to print.
pub fn uninstall() -> Result<Vec<String>, DoorError> {
    uninstall_with(&Host::system())
}

/// Where `install` and `uninstall` act. Outside tests: [`Host::system`] only.
#[derive(Debug, Clone)]
struct Host {
    /// `/`, or a test's temp folder.
    root: PathBuf,
    /// The owner of every file and folder written: root:root outside tests.
    owner: (u32, u32),
    euid: u32,
}

impl Host {
    fn system() -> Host {
        Host {
            root: PathBuf::from("/"),
            owner: (0, 0),
            // SAFETY: geteuid has no failure mode.
            euid: unsafe { libc::geteuid() },
        }
    }

    #[cfg(test)]
    fn under(root: &Path) -> Host {
        // SAFETY: getuid/getgid have no failure mode.
        let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
        Host {
            root: root.to_path_buf(),
            owner: (uid, gid),
            euid: 0,
        }
    }

    /// The real path of an absolute path of [`paths`].
    fn at(&self, absolute: &str) -> PathBuf {
        self.root.join(absolute.trim_start_matches('/'))
    }

    fn require_root(&self) -> Result<(), DoorError> {
        if self.euid == 0 {
            Ok(())
        } else {
            Err(DoorError::InstallNotRoot)
        }
    }

    fn apparmor_on(&self) -> bool {
        std::fs::read_to_string(self.at(paths::APPARMOR_ENABLED)).is_ok_and(|v| v.trim() == "Y")
    }

    /// `APPARMOR_PARSER` is a file.
    fn parser_present(&self) -> Result<(), DoorError> {
        match std::fs::metadata(self.at(paths::APPARMOR_PARSER)) {
            Ok(m) if m.is_file() => Ok(()),
            _ => Err(DoorError::InstallAppArmor(format!(
                "{}: not found",
                paths::APPARMOR_PARSER
            ))),
        }
    }

    /// `APPARMOR_PARSER <flag> <profile>` with an empty environment.
    fn apparmor_parser(&self, flag: &str, profile: &str) -> Result<(), DoorError> {
        let status = std::process::Command::new(self.at(paths::APPARMOR_PARSER))
            .arg(flag)
            .arg(self.at(profile))
            .env_clear()
            .current_dir(&self.root)
            .stdin(std::process::Stdio::null())
            .status()
            .map_err(|e| DoorError::InstallAppArmor(format!("{}: {e}", paths::APPARMOR_PARSER)))?;
        if !status.success() {
            return Err(DoorError::InstallAppArmor(format!(
                "{flag} {profile}: {status}"
            )));
        }
        Ok(())
    }
}

/// Every step of `install` after the inputs are read.
fn install_with(host: &Host, inputs: &TrustInputs) -> Result<Vec<String>, DoorError> {
    host.require_root()?;
    let text = trust_file_text(inputs);
    check_trust_text(inputs, &text, crate::RELEASE_KEYS)?;
    let io = |what: String| DoorError::InstallIo(what);
    let mut lines = Vec::new();

    let door = std::fs::read(host.at("/proc/self/exe"))
        .map_err(|e| io(format!("read /proc/self/exe: {e}")))?;
    check_static_door(&door)?;
    // Every check before the first write.
    let apparmor = host.apparmor_on();
    let pdir = folder_if_present(host, PROFILE_DIR)?;
    if apparmor {
        if pdir.is_none() {
            return Err(io(format!("{PROFILE_DIR}: missing")));
        }
        host.parser_present()?;
    }
    let dir = safe_folder(host, paths::INSTALL_DIR, true)?;
    replace_file(
        &dir,
        file_name(paths::INSTALLED),
        &door,
        paths::INSTALLED_MODE,
        Some(host.owner),
    )
    .map_err(|e| io(format!("write {}: {e}", paths::INSTALLED)))?;
    lines.push(format!(
        "installed {} (0{:o})",
        paths::INSTALLED,
        paths::INSTALLED_MODE
    ));

    let trust_name = file_name(paths::TRUST_FILE);
    let old = read_old(&dir, trust_name);
    replace_file(
        &dir,
        trust_name,
        text.as_bytes(),
        paths::TRUST_FILE_MODE,
        Some(host.owner),
    )
    .map_err(|e| io(format!("write {}: {e}", paths::TRUST_FILE)))?;
    lines.push(format!(
        "wrote {}: {} key(s), {} pin(s)",
        paths::TRUST_FILE,
        inputs.keys.len(),
        inputs.pins.len()
    ));
    match old {
        Ok(Some(old)) => lines.extend(removed_lines(&old, &text)),
        Ok(None) => {}
        Err(()) => lines.push(format!(
            "replaced {}: the old file could not be read",
            paths::TRUST_FILE
        )),
    }

    if let (true, Some(pdir)) = (apparmor, &pdir) {
        replace_file(
            pdir,
            file_name(paths::PROFILE_PATH),
            paths::PROFILE_TEXT.as_bytes(),
            0o644,
            Some(host.owner),
        )
        .map_err(|e| io(format!("write {}: {e}", paths::PROFILE_PATH)))?;
        host.apparmor_parser("-r", paths::PROFILE_PATH)?;
        lines.push(format!(
            "loaded the AppArmor profile {}",
            paths::PROFILE_PATH
        ));
    } else {
        lines.push("AppArmor is off: no profile loaded".into());
    }

    let folders = Folders {
        install: Some(&dir),
        profile: pdir.as_ref(),
    };
    for copy in paths::V1_COPIES {
        remove_copy(
            host,
            &folders,
            copy.name,
            copy.installed,
            copy.profile,
            &mut lines,
        )?;
    }
    Ok(lines)
}

/// The folder of [`paths::PROFILE_PATH`].
const PROFILE_DIR: &str = "/etc/apparmor.d";

/// The two folders `install` and `uninstall` remove files from, each
/// opened by [`folder_if_present`] (`None`: absent).
struct Folders<'a> {
    install: Option<&'a OwnedFd>,
    profile: Option<&'a OwnedFd>,
}

/// Every step of `uninstall`.
fn uninstall_with(host: &Host) -> Result<Vec<String>, DoorError> {
    host.require_root()?;
    let install = folder_if_present(host, paths::INSTALL_DIR)?;
    let profile = folder_if_present(host, PROFILE_DIR)?;
    let folders = Folders {
        install: install.as_ref(),
        profile: profile.as_ref(),
    };
    let mut lines = Vec::new();
    remove_copy(
        host,
        &folders,
        paths::PROFILE_NAME,
        paths::INSTALLED,
        paths::PROFILE_PATH,
        &mut lines,
    )?;
    if let Some(dir) = folders.install {
        remove_if_present(dir, paths::TRUST_FILE, &mut lines)?;
    }
    for copy in paths::V1_COPIES {
        remove_copy(
            host,
            &folders,
            copy.name,
            copy.installed,
            copy.profile,
            &mut lines,
        )?;
    }
    if lines.is_empty() {
        lines.push("nothing to remove: iii-door is not installed".into());
    }
    Ok(lines)
}

/// The new trust text must parse with this door's compiled keys
/// (`TrustFile::parse` on the exact text `install` writes): at most
/// `MAX_KEYS` keys and `MAX_PINS` pins, no test-only key, no key that is a
/// release key of this door. Runs before any write.
fn check_trust_text(
    inputs: &TrustInputs,
    text: &str,
    release: &[crate::TrustedKey],
) -> Result<(), DoorError> {
    if inputs.keys.len() > trust::MAX_KEYS || inputs.pins.len() > trust::MAX_PINS {
        return Err(DoorError::InstallInput(format!(
            "at most {} keys and {} pins",
            trust::MAX_KEYS,
            trust::MAX_PINS
        )));
    }
    if inputs
        .keys
        .iter()
        .any(|k| crate::KeyId::of(k) == crate::keys::TEST_ONLY_KEY_ID)
    {
        return Err(DoorError::InstallInput(
            "the test-only key of tests/vectors (its private key is public) cannot be trusted"
                .into(),
        ));
    }
    if inputs
        .keys
        .iter()
        .any(|k| release.iter().any(|r| r.id == crate::KeyId::of(k)))
    {
        return Err(DoorError::InstallInput(
            "a trusted key is a release key of this door (it needs no trust line)".into(),
        ));
    }
    TrustFile::parse(text.as_bytes(), release)
        .map(|_| ())
        .map_err(|_| {
            let alone = |k: &[u8; 32]| TrustInputs {
                keys: vec![*k],
                pins: vec![],
            };
            match inputs
                .keys
                .iter()
                .find(|k| TrustFile::parse(trust_file_text(&alone(k)).as_bytes(), release).is_err())
            {
                Some(k) => DoorError::InstallInput(format!(
                    "{} is not a usable Ed25519 public key",
                    crate::hex::encode_lower(k)
                )),
                None => DoorError::InstallInput("the trust file text does not parse".into()),
            }
        })
}

/// Refuse a door image that needs a program interpreter: under the
/// profile its exec is not a secure exec (`AT_SECURE` 0), so a dynamic
/// door would load `LD_PRELOAD` from any caller before its checks.
fn check_static_door(image: &[u8]) -> Result<(), DoorError> {
    let (offset, len) = crate::payload::program_headers(image, image.len() as u64)
        .map_err(|_| DoorError::InstallInput("/proc/self/exe is not an ELF executable".into()))?;
    let table = &image[offset as usize..offset as usize + len];
    if crate::payload::has_interpreter(table) {
        return Err(DoorError::InstallInput(
            "this iii-door is dynamically linked: install a static build \
             (cargo build --release --target <arch>-unknown-linux-musl)"
                .into(),
        ));
    }
    Ok(())
}

/// Old lines that the new text does not have (comments and empty lines
/// included only when they carry text).
fn removed_lines(old: &[u8], new: &str) -> Vec<String> {
    let kept: std::collections::HashSet<&[u8]> = new.as_bytes().split(|&c| c == b'\n').collect();
    old.split(|&c| c == b'\n')
        .filter(|l| !l.is_empty() && !kept.contains(l))
        .map(|l| {
            format!(
                "removed from {}: {}",
                paths::TRUST_FILE,
                one_line(&String::from_utf8_lossy(l))
            )
        })
        .collect()
}

/// The old trust file: `Ok(None)` when absent, `Err` when unreadable.
fn read_old(dir: &OwnedFd, name: &OsStr) -> Result<Option<Vec<u8>>, ()> {
    match open_nofollow(Some(dir), name, libc::O_RDONLY | libc::O_NONBLOCK) {
        Ok(fd) => {
            let file = std::fs::File::from(fd);
            let (mode, _, _) = stat(&file).map_err(|_| ())?;
            if mode & libc::S_IFMT != libc::S_IFREG {
                return Err(());
            }
            let mut bytes = Vec::new();
            file.take(trust::TRUST_FILE_MAX as u64 + 1)
                .read_to_end(&mut bytes)
                .map_err(|_| ())?;
            if bytes.len() > trust::TRUST_FILE_MAX {
                return Err(());
            }
            Ok(Some(bytes))
        }
        Err(e) if e.raw_os_error() == Some(libc::ENOENT) => Ok(None),
        Err(_) => Err(()),
    }
}

/// Unload `name` when loaded (by its profile file when there is one, else
/// through `.remove`), then remove the profile file and the installed copy.
/// A profile list that cannot be read is an error: the files stay while
/// the profile may still be loaded.
fn remove_copy(
    host: &Host,
    folders: &Folders<'_>,
    name: &str,
    installed: &str,
    profile: &str,
    lines: &mut Vec<String>,
) -> Result<(), DoorError> {
    let loaded = host.apparmor_on()
        && std::fs::read_to_string(host.at(paths::APPARMOR_PROFILES))
            .map(|list| loaded_in(&list, name))
            .map_err(|e| {
                DoorError::InstallAppArmor(format!(
                    "read {}: {e}; {profile} stays",
                    paths::APPARMOR_PROFILES
                ))
            })?;
    if loaded {
        if folders
            .profile
            .is_some_and(|dir| present(dir, file_name(profile)))
        {
            host.apparmor_parser("-R", profile)?;
        } else {
            std::fs::write(host.at(paths::APPARMOR_REMOVE), name).map_err(|e| {
                DoorError::InstallAppArmor(format!(
                    "unload {name} ({}): {e}",
                    paths::APPARMOR_REMOVE
                ))
            })?;
        }
        lines.push(format!("unloaded the AppArmor profile {name}"));
    }
    if let Some(dir) = folders.profile {
        remove_if_present(dir, profile, lines)?;
    }
    match folders.install {
        Some(dir) => remove_if_present(dir, installed, lines),
        None => Ok(()),
    }
}

/// Whether the kernel's profile list (`name (mode)` per line) has `name`.
fn loaded_in(list: &str, name: &str) -> bool {
    list.lines().any(|line| {
        line.strip_prefix(name)
            .is_some_and(|rest| rest.starts_with(" ("))
    })
}

/// Whether `dir` has an entry `name` (not followed).
fn present(dir: &OwnedFd, name: &OsStr) -> bool {
    let cname = CString::new(name.as_bytes()).expect("no NUL in a fixed path");
    // SAFETY: fstatat on an open folder with a NUL-terminated name into a
    // zeroed stat.
    unsafe {
        let mut st: libc::stat = std::mem::zeroed();
        libc::fstatat(
            dir.as_raw_fd(),
            cname.as_ptr(),
            &mut st,
            libc::AT_SYMLINK_NOFOLLOW,
        ) == 0
    }
}

/// `unlinkat` the file name of `path` in `dir` (its folder, opened by
/// [`folder_if_present`]).
fn remove_if_present(dir: &OwnedFd, path: &str, lines: &mut Vec<String>) -> Result<(), DoorError> {
    let cname = CString::new(file_name(path).as_bytes()).expect("no NUL in a fixed path");
    // SAFETY: unlinkat on an open folder with a NUL-terminated name.
    if unsafe { libc::unlinkat(dir.as_raw_fd(), cname.as_ptr(), 0) } == 0 {
        lines.push(format!("removed {path}"));
        return Ok(());
    }
    match std::io::Error::last_os_error() {
        e if e.raw_os_error() == Some(libc::ENOENT) => Ok(()),
        e => Err(DoorError::InstallIo(format!("remove {path}: {e}"))),
    }
}

fn file_name(path: &str) -> &OsStr {
    Path::new(path).file_name().expect("a file path")
}

/// Open the folder `absolute` under the host root, each part with
/// `O_NOFOLLOW`. Every folder above it must be the host owner's without
/// group or other write. `install_dir`: create missing parts (0755, the
/// host owner), and set the last folder's owner and mode 0755 explicitly;
/// otherwise the last folder must pass the same check.
fn safe_folder(host: &Host, absolute: &str, install_dir: bool) -> Result<OwnedFd, DoorError> {
    walk_folder(host, absolute, install_dir)?
        .ok_or_else(|| DoorError::InstallIo(format!("{absolute}: missing")))
}

/// [`safe_folder`] without creating: `None` when a part is absent.
fn folder_if_present(host: &Host, absolute: &str) -> Result<Option<OwnedFd>, DoorError> {
    walk_folder(host, absolute, false)
}

fn walk_folder(
    host: &Host,
    absolute: &str,
    install_dir: bool,
) -> Result<Option<OwnedFd>, DoorError> {
    let (uid, gid) = host.owner;
    let unsafe_folder = |shown: &str| {
        DoorError::InstallIo(format!(
            "{shown}: not a folder owned by root without group or other write: fix it first"
        ))
    };
    let mut dir = open_nofollow(
        None,
        host.root.as_os_str(),
        libc::O_RDONLY | libc::O_DIRECTORY,
    )
    .map_err(|e| DoorError::InstallIo(format!("/: {e}")))?;
    folder_ok(&dir, uid).map_err(|_| unsafe_folder("/"))?;
    let parts: Vec<&str> = absolute.trim_start_matches('/').split('/').collect();
    let mut shown = String::new();
    for (i, part) in parts.iter().enumerate() {
        shown.push('/');
        shown.push_str(part);
        let last = i + 1 == parts.len();
        let name = OsStr::new(part);
        let flags = libc::O_RDONLY | libc::O_DIRECTORY;
        let next = match open_nofollow(Some(&dir), name, flags) {
            Ok(fd) => fd,
            Err(e) if e.raw_os_error() == Some(libc::ENOENT) && install_dir => {
                let cname = CString::new(name.as_bytes()).expect("no NUL in a fixed path");
                // SAFETY: mkdirat on an open folder with a NUL-terminated name.
                if unsafe { libc::mkdirat(dir.as_raw_fd(), cname.as_ptr(), 0o700) } != 0 {
                    return Err(DoorError::InstallIo(format!(
                        "mkdir {shown}: {}",
                        std::io::Error::last_os_error()
                    )));
                }
                let fd = open_nofollow(Some(&dir), name, flags)
                    .map_err(|e| DoorError::InstallIo(format!("{shown}: {e}")))?;
                set_owner_mode(&fd, (uid, gid), paths::INSTALL_DIR_MODE)
                    .map_err(|e| DoorError::InstallIo(format!("{shown}: {e}")))?;
                fd
            }
            Err(e) if e.raw_os_error() == Some(libc::ENOENT) => return Ok(None),
            Err(e) if matches!(e.raw_os_error(), Some(libc::ELOOP | libc::ENOTDIR)) => {
                return Err(unsafe_folder(&shown));
            }
            Err(e) => return Err(DoorError::InstallIo(format!("{shown}: {e}"))),
        };
        if last && install_dir {
            set_owner_mode(&next, (uid, gid), paths::INSTALL_DIR_MODE)
                .map_err(|e| DoorError::InstallIo(format!("{shown}: {e}")))?;
        }
        folder_ok(&next, uid).map_err(|_| unsafe_folder(&shown))?;
        dir = next;
    }
    Ok(Some(dir))
}

fn folder_ok(fd: &OwnedFd, owner: u32) -> Result<(), RootPath> {
    let (mode, uid) = paths::walk::mode_uid(fd).map_err(|_| RootPath::Unreadable)?;
    paths::root_folder_decision(mode, uid, owner)
}

fn set_owner_mode(fd: &OwnedFd, (uid, gid): (u32, u32), mode: u32) -> std::io::Result<()> {
    // SAFETY: fchown/fchmod on an open descriptor.
    unsafe {
        if libc::fchown(fd.as_raw_fd(), uid, gid) != 0
            || libc::fchmod(fd.as_raw_fd(), mode as libc::mode_t) != 0
        {
            return Err(std::io::Error::last_os_error());
        }
    }
    Ok(())
}

/// `openat(dir, name, flags | O_NOFOLLOW | O_CLOEXEC)`.
fn open_nofollow(dir: Option<&OwnedFd>, name: &OsStr, flags: i32) -> std::io::Result<OwnedFd> {
    paths::walk::openat(dir, name, flags | libc::O_NOFOLLOW)
}

/// (mode, uid, size) of an open file.
fn stat(file: &std::fs::File) -> std::io::Result<(u32, u32, u64)> {
    use std::os::unix::fs::MetadataExt;
    let m = file.metadata()?;
    Ok((m.mode(), m.uid(), m.size()))
}

/// Create `name` in `dir` with `O_EXCL|O_NOFOLLOW` and `mode`, and write it.
fn write_new(dir: &OwnedFd, name: &OsStr, bytes: &[u8], mode: u32) -> std::io::Result<()> {
    let fd = create_excl(dir, name)?;
    // SAFETY: fchmod on our new file.
    if unsafe { libc::fchmod(fd.as_raw_fd(), mode as libc::mode_t) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    let mut file = std::fs::File::from(fd);
    file.write_all(bytes)?;
    file.sync_all()
}

fn create_excl(dir: &OwnedFd, name: &OsStr) -> std::io::Result<OwnedFd> {
    let cname = CString::new(name.as_bytes())?;
    // SAFETY: openat on an open folder with a NUL-terminated name.
    let fd = unsafe {
        libc::openat(
            dir.as_raw_fd(),
            cname.as_ptr(),
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            0o600 as libc::c_uint,
        )
    };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: a descriptor this call just opened.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

/// Write `bytes` to a temp file in `dir` (owner and mode set explicitly,
/// whatever the umask), fsync, and rename it over `name`.
fn replace_file(
    dir: &OwnedFd,
    name: &OsStr,
    bytes: &[u8],
    mode: u32,
    owner: Option<(u32, u32)>,
) -> std::io::Result<()> {
    let tmp = format!(".{}.tmp.{}", name.to_string_lossy(), std::process::id());
    let tmp = OsStr::new(&tmp);
    let ctmp = CString::new(tmp.as_bytes())?;
    let cname = CString::new(name.as_bytes())?;
    let result = (|| {
        let fd = create_excl(dir, tmp)?;
        if let Some(owner) = owner {
            set_owner_mode(&fd, owner, mode)?;
        } else {
            // SAFETY: fchmod on our new file.
            if unsafe { libc::fchmod(fd.as_raw_fd(), mode as libc::mode_t) } != 0 {
                return Err(std::io::Error::last_os_error());
            }
        }
        let mut file = std::fs::File::from(fd);
        file.write_all(bytes)?;
        file.sync_all()?;
        // SAFETY: renameat inside one open folder with NUL-terminated names.
        if unsafe {
            libc::renameat(
                dir.as_raw_fd(),
                ctmp.as_ptr(),
                dir.as_raw_fd(),
                cname.as_ptr(),
            )
        } != 0
        {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: fsync of the folder (durable rename); a failure is not fatal.
        unsafe { libc::fsync(dir.as_raw_fd()) };
        Ok(())
    })();
    if result.is_err() {
        // SAFETY: remove our temp file if it is still there.
        unsafe { libc::unlinkat(dir.as_raw_fd(), ctmp.as_ptr(), 0) };
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::payload::tests::{elf, native};
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    /// A fake host under a temp folder.
    struct Fake {
        dir: PathBuf,
        host: Host,
    }

    impl std::ops::Drop for Fake {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    const PARSER: &str = "#!/bin/sh\n\
        echo \"$* HOME=${HOME-unset}\" >> \"$0.log\"\n\
        [ -e \"$0.fail\" ] && exit 3\n\
        exit 0\n";

    fn mkdirs(path: &Path) {
        std::fs::create_dir_all(path).unwrap();
        let mut p = path.to_path_buf();
        loop {
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
            if !p.pop() || !p.starts_with(std::env::temp_dir()) || p == std::env::temp_dir() {
                break;
            }
        }
    }

    impl Fake {
        fn new(apparmor: bool) -> Fake {
            static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let dir =
                std::env::temp_dir().join(format!("iii-door-install-{}-{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let fake = Fake {
                host: Host::under(&dir),
                dir,
            };
            for d in [
                "usr/local",
                "usr/sbin",
                "etc/apparmor.d",
                "sys/module/apparmor/parameters",
                "sys/kernel/security/apparmor",
                "proc/self",
            ] {
                mkdirs(&fake.dir.join(d));
            }
            std::fs::write(fake.dir.join("proc/self/exe"), door_bytes()).unwrap();
            std::fs::write(
                fake.host.at(paths::APPARMOR_ENABLED),
                if apparmor { "Y\n" } else { "N\n" },
            )
            .unwrap();
            fake.loaded(&[]);
            std::fs::write(fake.host.at(paths::APPARMOR_REMOVE), "").unwrap();
            // Written by a child process: no writable descriptor of the
            // script ever exists in this (multi-threaded) test process.
            let parser = fake.host.at(paths::APPARMOR_PARSER);
            let mut child = std::process::Command::new("/bin/sh")
                .arg("-c")
                .arg("cat > \"$1\" && chmod 755 \"$1\"")
                .arg("sh")
                .arg(&parser)
                .stdin(std::process::Stdio::piped())
                .spawn()
                .unwrap();
            child
                .stdin
                .take()
                .unwrap()
                .write_all(PARSER.as_bytes())
                .unwrap();
            assert!(child.wait().unwrap().success());
            fake
        }

        fn loaded(&self, names: &[&str]) {
            let list: String = names
                .iter()
                .map(|n| format!("{n} (unconfined)\n"))
                .collect();
            std::fs::write(
                self.host.at(paths::APPARMOR_PROFILES),
                format!("{list}other (enforce)\n"),
            )
            .unwrap();
        }

        fn path(&self, absolute: &str) -> PathBuf {
            self.host.at(absolute)
        }

        fn parser_log(&self) -> String {
            let log = format!("{}.log", self.path(paths::APPARMOR_PARSER).display());
            std::fs::read_to_string(log)
                .unwrap_or_default()
                .replace(&self.dir.display().to_string(), "<root>")
        }

        fn v1_leftovers(&self) {
            mkdirs(&self.path(paths::INSTALL_DIR));
            for copy in paths::V1_COPIES {
                std::fs::write(self.path(copy.installed), b"v1").unwrap();
                std::fs::write(self.path(copy.profile), b"profile").unwrap();
            }
        }

        fn mode(&self, absolute: &str) -> u32 {
            std::fs::symlink_metadata(self.path(absolute))
                .unwrap()
                .mode()
                & 0o7777
        }
    }

    fn door_bytes() -> Vec<u8> {
        crate::payload::tests::static_elf(crate::payload::tests::native(), 512, false)
    }

    fn exists(path: &Path) -> bool {
        std::fs::symlink_metadata(path).is_ok()
    }

    fn key(n: u8) -> [u8; 32] {
        ed25519_dalek::SigningKey::from_bytes(&[n; 32])
            .verifying_key()
            .to_bytes()
    }

    fn inputs(keys: &[[u8; 32]], pins: &[(Role, u8)]) -> TrustInputs {
        TrustInputs {
            keys: keys.to_vec(),
            pins: pins
                .iter()
                .map(|&(role, b)| Pin {
                    role,
                    sha256: [b; 32],
                })
                .collect(),
        }
    }

    #[test]
    fn install_writes_everything_and_removes_the_v1_step() {
        let fake = Fake::new(true);
        fake.v1_leftovers();
        fake.loaded(&["iii-jail", "iii-sealed-vmm"]);
        let inputs = inputs(&[key(1)], &[(Role::Vmm, 2), (Role::Jail, 3)]);
        let lines = install_with(&fake.host, &inputs).unwrap();
        assert_eq!(
            lines,
            [
                "installed /usr/local/libexec/iii/iii-door (0711)",
                "wrote /usr/local/libexec/iii/iii-door.trust: 1 key(s), 2 pin(s)",
                "loaded the AppArmor profile /etc/apparmor.d/iii-door",
                "unloaded the AppArmor profile iii-jail",
                "removed /etc/apparmor.d/iii-jail",
                "removed /usr/local/libexec/iii/iii-jail",
                "unloaded the AppArmor profile iii-sealed-vmm",
                "removed /etc/apparmor.d/iii-sealed-vmm",
                "removed /usr/local/libexec/iii/iii-sealed-vmm",
            ]
        );
        assert_eq!(
            std::fs::read(fake.path(paths::INSTALLED)).unwrap(),
            door_bytes()
        );
        assert_eq!(fake.mode(paths::INSTALLED), 0o711);
        assert_eq!(fake.mode(paths::INSTALL_DIR), 0o755);
        let trust = std::fs::read_to_string(fake.path(paths::TRUST_FILE)).unwrap();
        assert_eq!(trust, trust_file_text(&inputs));
        assert_eq!(
            TrustFile::parse(trust.as_bytes(), crate::RELEASE_KEYS)
                .unwrap()
                .pins
                .len(),
            2
        );
        assert_eq!(fake.mode(paths::TRUST_FILE), 0o644);
        assert_eq!(
            std::fs::read_to_string(fake.path(paths::PROFILE_PATH)).unwrap(),
            paths::PROFILE_TEXT
        );
        assert_eq!(fake.mode(paths::PROFILE_PATH), 0o644);
        // apparmor_parser by its absolute path, with an empty environment.
        assert_eq!(
            fake.parser_log(),
            "-r <root>/etc/apparmor.d/iii-door HOME=unset\n\
             -R <root>/etc/apparmor.d/iii-jail HOME=unset\n\
             -R <root>/etc/apparmor.d/iii-sealed-vmm HOME=unset\n"
        );
        for copy in paths::V1_COPIES {
            assert!(!exists(&fake.path(copy.installed)));
            assert!(!exists(&fake.path(copy.profile)));
        }
        // No temp file is left.
        let names: Vec<_> = std::fs::read_dir(fake.path(paths::INSTALL_DIR))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        let mut names = names;
        names.sort();
        assert_eq!(names, ["iii-door", "iii-door.trust"]);
    }

    #[test]
    fn a_second_install_replaces_the_trust_file_and_names_what_it_removed() {
        let fake = Fake::new(true);
        install_with(&fake.host, &inputs(&[key(1), key(2)], &[(Role::Jail, 3)])).unwrap();
        let lines = install_with(&fake.host, &inputs(&[key(2)], &[])).unwrap();
        let removed: Vec<&String> = lines
            .iter()
            .filter(|l| l.starts_with("removed from"))
            .collect();
        assert_eq!(
            removed,
            [
                &format!(
                    "removed from {}: {}",
                    paths::TRUST_FILE,
                    trust::key_line(&key(1))
                ),
                &format!(
                    "removed from {}: {}",
                    paths::TRUST_FILE,
                    trust::pin_line(Role::Jail, &[3; 32])
                ),
            ]
        );
        assert_eq!(
            std::fs::read_to_string(fake.path(paths::TRUST_FILE)).unwrap(),
            trust_file_text(&inputs(&[key(2)], &[]))
        );
        // Idempotent: the same install again removes nothing.
        let again = install_with(&fake.host, &inputs(&[key(2)], &[])).unwrap();
        assert!(!again.iter().any(|l| l.starts_with("removed")));
    }

    #[test]
    fn apparmor_off_loads_no_profile_and_still_removes_v1_copies() {
        let fake = Fake::new(false);
        fake.v1_leftovers();
        let lines = install_with(&fake.host, &TrustInputs::default()).unwrap();
        assert!(lines.contains(&"AppArmor is off: no profile loaded".to_string()));
        assert!(!exists(&fake.path(paths::PROFILE_PATH)));
        assert_eq!(fake.parser_log(), "");
        for copy in paths::V1_COPIES {
            assert!(!exists(&fake.path(copy.installed)));
        }
        assert_eq!(
            std::fs::read_to_string(fake.path(paths::TRUST_FILE)).unwrap(),
            trust_file_text(&TrustInputs::default())
        );
    }

    #[test]
    fn a_loaded_v1_profile_without_its_file_is_unloaded_through_remove() {
        let fake = Fake::new(true);
        fake.loaded(&["iii-sealed-vmm"]);
        install_with(&fake.host, &TrustInputs::default()).unwrap();
        assert_eq!(
            std::fs::read_to_string(fake.path(paths::APPARMOR_REMOVE)).unwrap(),
            "iii-sealed-vmm"
        );
        assert!(!fake.parser_log().contains("-R"));
    }

    #[test]
    fn unsafe_folders_refuse_before_anything_is_written() {
        let fake = Fake::new(true);
        std::fs::set_permissions(
            fake.dir.join("usr/local"),
            std::fs::Permissions::from_mode(0o775),
        )
        .unwrap();
        let err = install_with(&fake.host, &TrustInputs::default()).unwrap_err();
        assert!(
            matches!(&err, DoorError::InstallIo(t) if t.starts_with("/usr/local:")),
            "{err:?}"
        );
        assert!(!exists(&fake.dir.join("usr/local/libexec")));

        // The install folder as a symlink.
        let fake = Fake::new(true);
        mkdirs(&fake.dir.join("usr/local/libexec"));
        mkdirs(&fake.dir.join("elsewhere"));
        std::os::unix::fs::symlink(fake.dir.join("elsewhere"), fake.path(paths::INSTALL_DIR))
            .unwrap();
        let err = install_with(&fake.host, &TrustInputs::default()).unwrap_err();
        assert!(
            matches!(&err, DoorError::InstallIo(t) if t.starts_with("/usr/local/libexec/iii:")),
            "{err:?}"
        );
        assert!(!exists(&fake.dir.join("elsewhere/iii-door")));

        // /etc/apparmor.d writable by others.
        let fake = Fake::new(true);
        std::fs::set_permissions(
            fake.dir.join("etc/apparmor.d"),
            std::fs::Permissions::from_mode(0o777),
        )
        .unwrap();
        let err = install_with(&fake.host, &TrustInputs::default()).unwrap_err();
        assert!(
            matches!(&err, DoorError::InstallIo(t) if t.starts_with("/etc/apparmor.d:")),
            "{err:?}"
        );
        assert!(!exists(&fake.path(paths::PROFILE_PATH)));
    }

    #[test]
    fn the_install_folder_gets_its_owner_and_mode_explicitly() {
        let fake = Fake::new(true);
        // Missing parents are made 0755; an existing install folder is reset.
        assert!(!exists(&fake.dir.join("usr/local/libexec")));
        install_with(&fake.host, &TrustInputs::default()).unwrap();
        assert_eq!(fake.mode("/usr/local/libexec"), 0o755);
        assert_eq!(fake.mode(paths::INSTALL_DIR), 0o755);
        std::fs::set_permissions(
            fake.path(paths::INSTALL_DIR),
            std::fs::Permissions::from_mode(0o777),
        )
        .unwrap();
        install_with(&fake.host, &TrustInputs::default()).unwrap();
        assert_eq!(fake.mode(paths::INSTALL_DIR), 0o755);
    }

    #[test]
    fn a_failing_parser_fails_the_install() {
        let fake = Fake::new(true);
        std::fs::write(
            format!("{}.fail", fake.path(paths::APPARMOR_PARSER).display()),
            "",
        )
        .unwrap();
        let err = install_with(&fake.host, &TrustInputs::default()).unwrap_err();
        assert!(
            matches!(&err, DoorError::InstallAppArmor(t) if t.starts_with("-r /etc/apparmor.d/iii-door:")),
            "{err:?}"
        );
    }

    #[test]
    fn not_root_refuses() {
        let mut fake = Fake::new(true);
        fake.host.euid = 1000;
        assert_eq!(
            install_with(&fake.host, &TrustInputs::default()),
            Err(DoorError::InstallNotRoot)
        );
        assert_eq!(uninstall_with(&fake.host), Err(DoorError::InstallNotRoot));
        assert!(!exists(&fake.path(paths::INSTALL_DIR)));
    }

    #[test]
    fn uninstall_removes_everything_once() {
        let fake = Fake::new(true);
        install_with(&fake.host, &inputs(&[key(1)], &[])).unwrap();
        fake.v1_leftovers();
        fake.loaded(&["iii-door", "iii-jail"]);
        let lines = uninstall_with(&fake.host).unwrap();
        assert_eq!(
            lines,
            [
                "unloaded the AppArmor profile iii-door",
                "removed /etc/apparmor.d/iii-door",
                "removed /usr/local/libexec/iii/iii-door",
                "removed /usr/local/libexec/iii/iii-door.trust",
                "unloaded the AppArmor profile iii-jail",
                "removed /etc/apparmor.d/iii-jail",
                "removed /usr/local/libexec/iii/iii-jail",
                "removed /etc/apparmor.d/iii-sealed-vmm",
                "removed /usr/local/libexec/iii/iii-sealed-vmm",
            ]
        );
        assert!(fake.parser_log().ends_with(
            "-R <root>/etc/apparmor.d/iii-door HOME=unset\n\
             -R <root>/etc/apparmor.d/iii-jail HOME=unset\n"
        ));
        fake.loaded(&[]);
        assert_eq!(
            uninstall_with(&fake.host).unwrap(),
            ["nothing to remove: iii-door is not installed"]
        );
    }

    #[test]
    fn an_unreadable_profile_list_keeps_the_files() {
        let fake = Fake::new(true);
        fake.v1_leftovers();
        std::fs::remove_file(fake.host.at(paths::APPARMOR_PROFILES)).unwrap();
        let err = uninstall_with(&fake.host).unwrap_err();
        assert!(matches!(err, DoorError::InstallAppArmor(_)));
        assert!(exists(&fake.path(paths::V1_COPIES[0].installed)));
    }

    #[test]
    fn a_release_key_is_refused_as_a_trust_line() {
        let k = key(9);
        let release = [crate::TrustedKey {
            id: crate::KeyId::of(&k),
            public: k,
        }];
        let one = inputs(&[k], &[]);
        let text = trust_file_text(&one);
        assert!(matches!(
            check_trust_text(&one, &text, &release),
            Err(DoorError::InstallInput(t)) if t.contains("release key")
        ));
        assert_eq!(check_trust_text(&one, &text, &[]), Ok(()));
        let many = TrustInputs {
            keys: (0..=trust::MAX_KEYS as u8).map(key).collect(),
            pins: vec![],
        };
        assert!(matches!(
            check_trust_text(&many, &trust_file_text(&many), &[]),
            Err(DoorError::InstallInput(t)) if t.contains("at most")
        ));
    }

    #[test]
    fn a_dynamic_door_is_refused_before_anything_is_written() {
        let fake = Fake::new(true);
        let dynamic = crate::payload::tests::static_elf(crate::payload::tests::native(), 512, true);
        std::fs::write(fake.dir.join("proc/self/exe"), dynamic).unwrap();
        assert!(matches!(
            install_with(&fake.host, &inputs(&[], &[])),
            Err(DoorError::InstallInput(t)) if t.contains("dynamically linked")
        ));
        std::fs::write(fake.dir.join("proc/self/exe"), b"not an ELF").unwrap();
        assert!(matches!(
            install_with(&fake.host, &inputs(&[], &[])),
            Err(DoorError::InstallInput(t)) if t.contains("not an ELF")
        ));
        assert!(!exists(&fake.path(paths::INSTALL_DIR)));
        assert_eq!(fake.parser_log(), "");
    }

    #[test]
    fn a_missing_parser_or_profile_folder_refuses_before_anything_is_written() {
        let fake = Fake::new(true);
        std::fs::remove_file(fake.path(paths::APPARMOR_PARSER)).unwrap();
        assert!(matches!(
            install_with(&fake.host, &inputs(&[], &[])),
            Err(DoorError::InstallAppArmor(t)) if t.contains("not found")
        ));
        let fake = Fake::new(true);
        std::fs::remove_dir(fake.path(PROFILE_DIR)).unwrap();
        assert!(matches!(
            install_with(&fake.host, &inputs(&[], &[])),
            Err(DoorError::InstallIo(t)) if t.contains("missing")
        ));
        assert!(!exists(&fake.path(paths::INSTALL_DIR)));
        // AppArmor off: neither is needed.
        let fake = Fake::new(false);
        std::fs::remove_file(fake.path(paths::APPARMOR_PARSER)).unwrap();
        std::fs::remove_dir(fake.path(PROFILE_DIR)).unwrap();
        assert!(install_with(&fake.host, &inputs(&[], &[])).is_ok());
    }

    #[test]
    fn uninstall_refuses_an_unsafe_folder_and_removes_nothing() {
        let fake = Fake::new(true);
        install_with(&fake.host, &inputs(&[], &[])).unwrap();
        std::fs::set_permissions(
            fake.path(PROFILE_DIR),
            std::fs::Permissions::from_mode(0o777),
        )
        .unwrap();
        assert!(matches!(
            uninstall_with(&fake.host),
            Err(DoorError::InstallIo(t)) if t.contains("/etc/apparmor.d")
        ));
        assert!(exists(&fake.path(paths::INSTALLED)));
        assert!(exists(&fake.path(paths::PROFILE_PATH)));
    }

    #[test]
    fn the_fixed_files_live_in_the_two_checked_folders() {
        let in_dir = |file: &str, dir: &str| Path::new(file).parent() == Some(Path::new(dir));
        assert!(in_dir(paths::PROFILE_PATH, PROFILE_DIR));
        assert!(in_dir(paths::INSTALLED, paths::INSTALL_DIR));
        assert!(in_dir(paths::TRUST_FILE, paths::INSTALL_DIR));
        for copy in paths::V1_COPIES {
            assert!(in_dir(copy.installed, paths::INSTALL_DIR));
            assert!(in_dir(copy.profile, PROFILE_DIR));
        }
    }

    #[test]
    fn only_an_option_that_reads_input_needs_the_reader() {
        let mut options = InstallOptions::default();
        assert!(!needs_input(&options));
        options.trust_dev_key = true;
        assert!(needs_input(&options));
        let options = InstallOptions {
            trust_build: Some("/x".into()),
            ..InstallOptions::default()
        };
        assert!(needs_input(&options));
        let options = InstallOptions {
            trust_keys: vec!["/x".into()],
            ..InstallOptions::default()
        };
        assert!(needs_input(&options));
    }

    #[test]
    fn the_test_only_key_is_refused_before_anything_is_written() {
        let test_only =
            crate::devkey::parse_key_file(include_bytes!("../tests/vectors/test-only-key.pub"))
                .unwrap();
        let fake = Fake::new(true);
        assert!(matches!(
            install_with(&fake.host, &inputs(&[key(1), test_only], &[])),
            Err(DoorError::InstallInput(t)) if t.contains("test-only key")
        ));
        assert!(!exists(&fake.path(paths::INSTALL_DIR)));
        // The parse alone refuses it too.
        let alone = inputs(&[test_only], &[]);
        assert!(TrustFile::parse(trust_file_text(&alone).as_bytes(), &[]).is_err());
    }

    #[test]
    fn a_key_that_is_not_usable_is_named() {
        // The identity point: small order, refused by the trust file parse.
        let mut identity = [0u8; 32];
        identity[0] = 1;
        let one = inputs(&[key(1), identity], &[]);
        assert!(matches!(
            check_trust_text(&one, &trust_file_text(&one), &[]),
            Err(DoorError::InstallInput(t))
                if t.starts_with(&crate::hex::encode_lower(&identity)) && t.contains("not a usable")
        ));
    }

    #[test]
    fn trust_file_text_is_header_keys_then_pins() {
        let text = trust_file_text(&inputs(&[key(1)], &[(Role::Vmm, 2), (Role::Jail, 3)]));
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines[0].starts_with('#'));
        assert_eq!(lines[1], trust::key_line(&key(1)));
        assert_eq!(lines[2], trust::pin_line(Role::Vmm, &[2; 32]));
        assert_eq!(lines[3], trust::pin_line(Role::Jail, &[3; 32]));
        assert!(text.ends_with('\n'));
    }

    #[test]
    fn reader_decisions() {
        let lookup = |name: &str| match name {
            "dev" => Some(Passwd {
                uid: 1000,
                gid: 1001,
                home: "/home/dev".into(),
            }),
            "toor" => Some(Passwd {
                uid: 0,
                gid: 0,
                home: "/root".into(),
            }),
            _ => None,
        };
        let r = |v: Option<&str>| reader_for(v.map(OsStr::new), lookup);
        assert_eq!(r(None), Ok(Reader::Root));
        assert_eq!(r(Some("")), Ok(Reader::Root));
        assert_eq!(r(Some("root")), Ok(Reader::Root));
        assert_eq!(r(Some("toor")), Ok(Reader::Root));
        assert_eq!(
            r(Some("dev")),
            Ok(Reader::User {
                name: "dev".into(),
                uid: 1000,
                gid: 1001,
                home: "/home/dev".into(),
            })
        );
        assert!(matches!(r(Some("ghost")), Err(DoorError::InstallInput(_))));
        let bad = OsStr::from_bytes(b"d\xffv");
        assert!(matches!(
            reader_for(Some(bad), lookup),
            Err(DoorError::InstallInput(_))
        ));
        // The real lookup reads the passwd database.
        assert_eq!(getpwnam("root").map(|p| p.uid), Some(0));
        assert_eq!(getpwnam("iii-door-no-such-user"), None);
    }

    /// A user's temp home with input files, read by the forked child as
    /// this (non-root) user without the id drop.
    struct Home {
        dir: PathBuf,
    }

    impl std::ops::Drop for Home {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    impl Home {
        fn new() -> Home {
            static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let dir =
                std::env::temp_dir().join(format!("iii-door-home-{}-{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Home { dir }
        }

        fn reader(&self) -> Reader {
            Reader::User {
                name: "tester".into(),
                uid: unsafe { libc::getuid() },
                gid: unsafe { libc::getgid() },
                home: self.dir.clone(),
            }
        }

        fn read(&self, options: &InstallOptions) -> Result<(TrustInputs, Vec<String>), DoorError> {
            read_inputs_noted(&self.reader(), options, DropIds::Skip)
        }

        fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
            let path = self.dir.join(name);
            std::fs::write(&path, bytes).unwrap();
            path
        }
    }

    fn keys(paths: &[&Path]) -> InstallOptions {
        InstallOptions {
            trust_keys: paths.iter().map(|p| p.to_path_buf()).collect(),
            ..InstallOptions::default()
        }
    }

    fn input_error(r: Result<(TrustInputs, Vec<String>), DoorError>) -> String {
        match r {
            Err(DoorError::InstallInput(text)) => text,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_child_reads_key_files_in_order_without_repeats() {
        let home = Home::new();
        let a = home.file("a.pub", devkey::key_file_text(&key(1)).as_bytes());
        let b = home.file("b.pub", devkey::key_file_text(&key(2)).as_bytes());
        let (inputs, notes) = home.read(&keys(&[&b, &a, &b])).unwrap();
        assert_eq!(inputs.keys, [key(2), key(1)]);
        assert!(inputs.pins.is_empty() && notes.is_empty());
    }

    #[test]
    fn the_child_refuses_bad_key_files() {
        let home = Home::new();
        let upper = home.file(
            "upper.pub",
            devkey::key_file_text(&key(1)).to_uppercase().as_bytes(),
        );
        assert!(input_error(home.read(&keys(&[&upper]))).contains("not a public key file"));
        let long = home.file("long.pub", &[b'a'; 66]);
        assert!(input_error(home.read(&keys(&[&long]))).contains("larger than 65 bytes"));
        let target = home.file("t.pub", devkey::key_file_text(&key(1)).as_bytes());
        let link = home.dir.join("link.pub");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(input_error(home.read(&keys(&[&link]))).starts_with(&link.display().to_string()));
        assert!(input_error(home.read(&keys(&[&home.dir]))).contains("not a regular file"));
        let missing = home.dir.join("missing.pub");
        assert!(input_error(home.read(&keys(&[&missing]))).contains("No such file"));
        // A FIFO is refused at once (O_NONBLOCK), never waited on.
        let fifo = home.dir.join("fifo.pub");
        let c = CString::new(fifo.as_os_str().as_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        assert!(input_error(home.read(&keys(&[&fifo]))).contains("not a regular file"));
        // 32 bytes that are not a curve point.
        if let Some(bad) = (0..=255u8)
            .map(|b| [b; 32])
            .find(|k| ed25519_dalek::VerifyingKey::from_bytes(k).is_err())
        {
            let p = home.file("off.pub", devkey::key_file_text(&bad).as_bytes());
            assert!(input_error(home.read(&keys(&[&p]))).contains("not a public key file"));
        }
    }

    #[test]
    fn the_child_makes_the_dev_key_once_and_reuses_it() {
        let home = Home::new();
        let options = InstallOptions {
            trust_dev_key: true,
            ..InstallOptions::default()
        };
        let (first, notes) = home.read(&options).unwrap();
        let private = home.dir.join(devkey::DEV_KEY_REL);
        let public = home.dir.join(devkey::DEV_PUB_REL);
        assert_eq!(
            notes,
            [
                format!("created the dev key {} for tester", private.display()),
                format!("trusted the dev key of tester ({})", public.display()),
            ]
        );
        let meta = |p: &Path| std::fs::symlink_metadata(p).unwrap();
        assert_eq!(meta(&private).mode() & 0o7777, devkey::DEV_KEY_MODE);
        assert_eq!(meta(&public).mode() & 0o7777, devkey::DEV_PUB_MODE);
        assert_eq!(meta(private.parent().unwrap()).mode() & 0o777, 0o700);
        let seed = devkey::parse_key_file(&std::fs::read(&private).unwrap()).unwrap();
        let derived = ed25519_dalek::SigningKey::from_bytes(&seed)
            .verifying_key()
            .to_bytes();
        assert_eq!(first.keys, [derived]);
        assert_eq!(
            std::fs::read(&public).unwrap(),
            devkey::key_file_text(&derived).as_bytes()
        );
        // Again: the same key, nothing created; a stale .pub is rewritten.
        std::fs::write(&public, devkey::key_file_text(&key(7))).unwrap();
        let (second, notes) = home.read(&options).unwrap();
        assert_eq!(second.keys, first.keys);
        assert_eq!(notes.len(), 1);
        assert_eq!(
            std::fs::read(&public).unwrap(),
            devkey::key_file_text(&derived).as_bytes()
        );
        // With --trust-key of the same key: one line.
        let (both, _) = home
            .read(&InstallOptions {
                trust_keys: vec![public.clone()],
                trust_dev_key: true,
                trust_build: None,
            })
            .unwrap();
        assert_eq!(both.keys, first.keys);
    }

    #[test]
    fn the_child_refuses_an_unsafe_dev_key() {
        let options = InstallOptions {
            trust_dev_key: true,
            ..InstallOptions::default()
        };
        let home = Home::new();
        home.read(&options).unwrap();
        let private = home.dir.join(devkey::DEV_KEY_REL);
        std::fs::set_permissions(&private, std::fs::Permissions::from_mode(0o640)).unwrap();
        assert!(input_error(home.read(&options)).contains("group or other"));

        let home = Home::new();
        std::fs::create_dir_all(private_dir(&home)).unwrap();
        let elsewhere = home.file("elsewhere", devkey::key_file_text(&[1; 32]).as_bytes());
        std::os::unix::fs::symlink(&elsewhere, home.dir.join(devkey::DEV_KEY_REL)).unwrap();
        assert!(input_error(home.read(&options)).contains("dev-key"));

        let home = Home::new();
        std::fs::create_dir_all(private_dir(&home)).unwrap();
        let p = home.dir.join(devkey::DEV_KEY_REL);
        std::fs::write(&p, "not a key\n").unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(input_error(home.read(&options)).contains("not a dev key"));
    }

    fn private_dir(home: &Home) -> PathBuf {
        home.dir
            .join(devkey::DEV_KEY_REL)
            .parent()
            .unwrap()
            .to_path_buf()
    }

    #[test]
    fn the_child_pins_a_build_folder() {
        use sha2::{Digest, Sha256};
        let home = Home::new();
        let vmm = elf(native(), 5000);
        let jail = elf(native(), 4000);
        home.file("sandbox-libkrun", &vmm);
        home.file("iii-jail", &jail);
        let options = InstallOptions {
            trust_build: Some(home.dir.clone()),
            ..InstallOptions::default()
        };
        let (inputs, _) = home.read(&options).unwrap();
        let mut want = Vec::new();
        if native() == Arch::X86_64 {
            want.push(Pin {
                role: Role::Vmm,
                sha256: Sha256::digest(&vmm).into(),
            });
        }
        want.push(Pin {
            role: Role::Jail,
            sha256: Sha256::digest(&jail).into(),
        });
        assert_eq!(inputs.pins, want);

        home.file(
            "iii-jail",
            b"#!/bin/sh\nexit 0\n                                                   ",
        );
        assert!(input_error(home.read(&options)).contains("not a native ELF executable"));
        std::fs::remove_file(home.dir.join("iii-jail")).unwrap();
        assert!(input_error(home.read(&options)).contains("iii-jail"));
    }

    #[test]
    fn root_reads_only_root_owned_inputs_and_never_a_dev_key() {
        let options = InstallOptions {
            trust_dev_key: true,
            ..InstallOptions::default()
        };
        assert_eq!(
            read_inputs(&Reader::Root, &options),
            Err(DoorError::InstallNoSudoUser)
        );
        if unsafe { libc::geteuid() } != 0 {
            let home = Home::new();
            let p = home.file("a.pub", devkey::key_file_text(&key(1)).as_bytes());
            let err = read_inputs(&Reader::Root, &keys(&[&p])).unwrap_err();
            assert!(
                matches!(&err, DoorError::InstallInput(t) if t.contains("root-owned")),
                "{err:?}"
            );
        }
        // A root-owned file passes the path check, then the key rules.
        let err = read_inputs(&Reader::Root, &keys(&[Path::new("/etc/passwd")])).unwrap_err();
        assert!(
            matches!(&err, DoorError::InstallInput(t) if t.contains("larger than 65 bytes")),
            "{err:?}"
        );
    }

    #[test]
    fn the_wire_lines_must_match_the_options() {
        let k = format!("key {}", crate::hex::encode_lower(&key(1)));
        let pin = |r: &str| format!("pin {r} {}", "ab".repeat(32));
        let check = |lines: &[&str], want: &[Expect]| {
            let raw: Vec<&[u8]> = lines.iter().map(|l| l.as_bytes()).collect();
            check_lines(&raw, want)
        };
        assert!(check(&[&k], &[Expect::Key]).is_some());
        assert!(check(&["created", &k], &[Expect::DevKey]).is_some());
        assert!(
            check(
                &[&k, &pin("vmm"), &pin("jail")],
                &[Expect::Key, Expect::Pin(Role::Vmm), Expect::Pin(Role::Jail)]
            )
            .is_some()
        );
        // Too many, too few, out of order, unknown, `created` out of place.
        assert!(check(&[&k, &k], &[Expect::Key]).is_none());
        assert!(check(&[], &[Expect::Key]).is_none());
        assert!(
            check(
                &[&pin("jail"), &pin("vmm")],
                &[Expect::Pin(Role::Vmm), Expect::Pin(Role::Jail)]
            )
            .is_none()
        );
        assert!(check(&[&pin("vmm")], &[Expect::Key]).is_none());
        assert!(check(&["created", &k], &[Expect::Key]).is_none());
        assert!(check(&["created", "created", &k], &[Expect::DevKey]).is_none());
        assert!(check(&["key 00"], &[Expect::Key]).is_none());
        assert!(check(&[&format!("{k} x")], &[Expect::Key]).is_none());
        assert!(check(&["pin root 00"], &[Expect::Pin(Role::Jail)]).is_none());
        // Round trip of every line kind.
        for line in [
            Line::Key(key(3)),
            Line::Pin(Pin {
                role: Role::Vmm,
                sha256: [5; 32],
            }),
            Line::Created,
        ] {
            let wire = line.to_wire();
            assert_eq!(Line::from_wire(wire.trim_end().as_bytes()), Some(line));
        }
    }

    #[test]
    fn the_drop_check_reads_the_kernel_state() {
        let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
        if uid != 0 {
            assert_eq!(verify_dropped(uid, gid), Ok(()));
            assert!(verify_dropped(0, gid).is_err());
            assert!(verify_dropped(uid, gid.wrapping_add(1)).is_err());
            // Not root: initgroups fails, so the drop never reports success.
            assert!(drop_to("root", uid, gid, unsafe { libc::getppid() }).is_err());
        }
    }
}
