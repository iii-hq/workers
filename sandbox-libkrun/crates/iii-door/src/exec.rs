//! The one path for `check` and exec (design sections 4.3, 4.4, 12, review
//! M1, L1).
//!
//! ```text
//! admit(request): entry checks ─ env rule ─ fds (CLOEXEC) ─ native arch ─ memfd_noexec
//!                 ─ trust file ─ payload (seal, copy for jail, hash, ELF) ─ signature file ─ verify::admit
//! check:  admit, drop it, exit 0
//! exec:   admit ─ reset signal mask and dispositions ─ execveat(fd, "", [argv0, mode, args…], envp, AT_EMPTY_PATH)
//! ```
//!
//! The exec keeps the PID, parent, PDEATHSIG, no_new_privs, cwd and every
//! descriptor that is not close-on-exec; the door's own descriptors (payload,
//! signature, status, trust file) are close-on-exec. `envp` is empty for role
//! `vmm` and the door's environment for role `jail`.

use crate::{
    arch::Arch,
    cli::Request,
    entry,
    error::DoorError,
    payload,
    role::{ArgRule, EnvRule},
    sigfile::{SIG_FILE_MAX, SignatureFile},
    trust::TrustFile,
    verify::{self, Admission},
};
use std::ffi::{CString, OsString};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};

/// The descriptor to exec.
#[derive(Debug)]
pub enum ExecFd {
    /// The caller's payload-fd (role `vmm`).
    Caller(i32),
    /// The door's private copy (role `jail`).
    Copy(OwnedFd),
}

impl ExecFd {
    fn raw(&self) -> i32 {
        match self {
            ExecFd::Caller(fd) => *fd,
            ExecFd::Copy(fd) => fd.as_raw_fd(),
        }
    }
}

/// An admitted payload.
#[derive(Debug)]
pub struct Admitted {
    pub fd: ExecFd,
    pub admission: Admission,
}

/// Every check of the module's diagram. The signature is read from
/// `request.signature_fd` with `pread` from offset 0 (never the shared file
/// offset: one adapter memfd may serve concurrent doors), at most
/// `sigfile::SIG_FILE_MAX` + 1 bytes (more is [`DoorError::SignatureRead`]),
/// then `SignatureFile::parse`. A descriptor that cannot `pread` (a pipe) is
/// [`DoorError::SignatureRead`].
pub fn admit(request: &Request) -> Result<Admitted, DoorError> {
    let status = entry::ProcStatus::parse(&entry::read_status()?)?;
    entry::check_process(&status, entry::dumpable())?;
    entry::check_user_namespace()?;
    entry::check_env(request.role, env_is_empty())?;
    entry::check_fds(request.payload_fd, request.signature_fd)?;
    let arch = Arch::native().ok_or(DoorError::UnsupportedArch)?;
    payload::check_memfd_exec_allowed()?;
    let trust = match crate::trust::read_trust_file(std::path::Path::new(crate::paths::TRUST_FILE))?
    {
        Some(bytes) => TrustFile::parse(&bytes, crate::RELEASE_KEYS)?,
        None => TrustFile::default(),
    };
    admit_payload(request, arch, &trust)
}

/// The checks after the entry checks, the trust file and the descriptor
/// check: payload, copy (role `jail`), hash, signature, decision.
pub(crate) fn admit_payload(
    request: &Request,
    arch: Arch,
    trust: &TrustFile,
) -> Result<Admitted, DoorError> {
    // SAFETY: `check_fds` proved the number open; the borrow ends with this call.
    let caller = unsafe { BorrowedFd::borrow_raw(request.payload_fd) };
    let size = payload::check_sealed(caller)?;
    let (fd, sha256) = if request.role.copies_payload() {
        let copy = payload::private_copy(caller, size)?;
        let sha256 = payload::hash(copy.as_fd(), size, arch)?;
        (ExecFd::Copy(copy), sha256)
    } else {
        (
            ExecFd::Caller(request.payload_fd),
            payload::hash(caller, size, arch)?,
        )
    };
    // The exec under the profile is not a secure exec (`AT_SECURE` 0): a
    // role that passes the environment on runs static payloads only, or
    // `LD_PRELOAD` from that environment would run under the label.
    if request.role.env_rule() == crate::role::EnvRule::PassThrough {
        // SAFETY: `fd` owns or borrows an open descriptor for this call.
        payload::check_static(unsafe { BorrowedFd::borrow_raw(fd.raw()) }, size)?;
    }
    // A pin admits without reading the signature (`verify::admit` step 1).
    let signature = match request.signature_fd {
        Some(sig) if !trust.pinned(request.role, &sha256) => {
            // SAFETY: as above.
            Some(read_signature(unsafe { BorrowedFd::borrow_raw(sig) })?)
        }
        _ => None,
    };
    let admission = verify::admit(
        request.role,
        arch,
        &sha256,
        signature.as_ref(),
        trust,
        crate::RELEASE_KEYS,
        crate::EPOCH_MIN,
    )?;
    Ok(Admitted { fd, admission })
}

/// Read and parse the signature file from offset 0 of `fd`.
fn read_signature(fd: BorrowedFd<'_>) -> Result<SignatureFile, DoorError> {
    let mut buf = [0u8; SIG_FILE_MAX + 1];
    let mut len = 0;
    while len < buf.len() {
        // SAFETY: the slice is valid for its length.
        let n = unsafe {
            libc::pread(
                fd.as_raw_fd(),
                buf[len..].as_mut_ptr().cast(),
                buf.len() - len,
                len as libc::off_t,
            )
        };
        if n < 0 {
            if std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            return Err(DoorError::SignatureRead);
        }
        if n == 0 {
            break;
        }
        len += n as usize;
    }
    if len > SIG_FILE_MAX {
        return Err(DoorError::SignatureRead);
    }
    SignatureFile::parse(&buf[..len])
}

unsafe extern "C" {
    static environ: *const *const libc::c_char;
}

/// Whether the process environment is empty: the raw `environ` (entries
/// without `=` count too).
fn env_is_empty() -> bool {
    // SAFETY: `environ` is the C library's environment array; nothing in the
    // door changes it.
    unsafe { environ.is_null() || (*environ).is_null() }
}

/// The largest signal number (`_NSIG - 1` on x86_64 and aarch64).
const SIG_MAX: libc::c_int = 64;

/// Reset the signal mask to empty and every catchable signal to `SIG_DFL`.
///
/// Raw `rt_sigaction`/`rt_sigprocmask` (8-byte kernel sigset): the C
/// library would refuse the signals it reserves for itself (32 to 34),
/// whose ignored state would otherwise survive the exec. The dispositions go
/// first, so a pending signal unblocked by the mask meets its default.
pub fn reset_signals() {
    // The kernel's struct sigaction on x86_64 and aarch64: handler, flags,
    // restorer, mask; all zero is SIG_DFL with no flags.
    let default = [0u64; 4];
    for sig in 1..=SIG_MAX {
        if sig == libc::SIGKILL || sig == libc::SIGSTOP {
            continue;
        }
        // SAFETY: a valid kernel sigaction of zeros; no old action asked.
        unsafe {
            libc::syscall(
                libc::SYS_rt_sigaction,
                sig,
                default.as_ptr(),
                std::ptr::null_mut::<u64>(),
                8usize,
            );
        }
    }
    let empty: u64 = 0;
    // SAFETY: an 8-byte empty set; no old set asked.
    unsafe {
        libc::syscall(
            libc::SYS_rt_sigprocmask,
            libc::SIG_SETMASK,
            &empty as *const u64,
            std::ptr::null_mut::<u64>(),
            8usize,
        );
    }
}

/// Exec the admitted payload in place. Returns only on failure
/// ([`DoorError::Exec`]).
///
/// `argv` is `[role.argv0(), mode, args…]`; the mode and argument rules are
/// checked again here (`cli::parse` checked them first). `envp` is empty for
/// role `vmm` and the door's own `environ` for role `jail`.
pub fn exec(
    admitted: Admitted,
    request: &Request,
    mode: &OsString,
    args: &[OsString],
) -> DoorError {
    let role = request.role;
    if !role.allows_mode(mode.as_encoded_bytes()) {
        return DoorError::Mode;
    }
    if role.arg_rule() == ArgRule::None && !args.is_empty() {
        return DoorError::VmmArgs;
    }
    let Ok(strings) = std::iter::once(role.argv0().as_bytes())
        .chain(std::iter::once(mode.as_encoded_bytes()))
        .chain(args.iter().map(|a| a.as_encoded_bytes()))
        .map(|a| CString::new(a.to_vec()))
        .collect::<Result<Vec<CString>, _>>()
    else {
        return DoorError::Usage;
    };
    let mut argv: Vec<*const libc::c_char> = strings.iter().map(|s| s.as_ptr()).collect();
    argv.push(std::ptr::null());
    let no_env: [*const libc::c_char; 1] = [std::ptr::null()];
    let envp = match role.env_rule() {
        EnvRule::Empty => no_env.as_ptr(),
        // SAFETY: reads the C library's environment pointer.
        EnvRule::PassThrough => unsafe { environ },
    };
    reset_signals();
    // SAFETY: NUL-terminated argv and envp arrays that outlive the call; an
    // empty path with AT_EMPTY_PATH execs the descriptor itself.
    unsafe {
        libc::syscall(
            libc::SYS_execveat,
            admitted.fd.raw(),
            c"".as_ptr(),
            argv.as_ptr(),
            envp,
            libc::AT_EMPTY_PATH,
        );
    }
    DoorError::Exec(
        std::io::Error::last_os_error()
            .raw_os_error()
            .unwrap_or(libc::EIO),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::payload::tests::{elf, memfd, native, sealed};
    use crate::{
        keys::{KeyId, TrustedKey},
        message::signed_message,
        role::Role,
        trust::Pin,
    };
    use sha2::{Digest, Sha256};
    use std::os::fd::FromRawFd;

    fn seed() -> [u8; 32] {
        crate::devkey::parse_key_file(include_bytes!("../tests/vectors/test-only-key")).unwrap()
    }

    fn test_key() -> TrustedKey {
        let public = ed25519_dalek::SigningKey::from_bytes(&seed())
            .verifying_key()
            .to_bytes();
        TrustedKey {
            id: KeyId::of(&public),
            public,
        }
    }

    fn sign(role: Role, sha256: &[u8; 32]) -> SignatureFile {
        let key = ed25519_dalek::SigningKey::from_bytes(&seed());
        let message = signed_message(role, native(), crate::EPOCH_MIN, sha256);
        SignatureFile {
            role,
            arch: native(),
            epoch: crate::EPOCH_MIN,
            key: test_key().id,
            sig: ed25519_dalek::Signer::sign(&key, message.as_bytes()).to_bytes(),
        }
    }

    fn sig_fd(text: &[u8]) -> OwnedFd {
        memfd(text, 0o644, payload::REQUIRED_SEALS)
    }

    fn trusting() -> TrustFile {
        TrustFile {
            keys: vec![test_key()],
            pins: vec![],
        }
    }

    fn request(role: Role, payload: &OwnedFd, sig: Option<&OwnedFd>) -> Request {
        Request {
            role,
            payload_fd: payload.as_raw_fd(),
            signature_fd: sig.map(|s| s.as_raw_fd()),
        }
    }

    #[test]
    fn role_jail_refuses_a_payload_with_an_interpreter_and_vmm_does_not() {
        let bytes = crate::payload::tests::static_elf(native(), 4096, true);
        let sha256: [u8; 32] = Sha256::digest(&bytes).into();
        let payload = sealed(&bytes);
        let trust = TrustFile {
            keys: vec![],
            pins: vec![
                Pin {
                    role: Role::Jail,
                    sha256,
                },
                Pin {
                    role: Role::Vmm,
                    sha256,
                },
            ],
        };
        assert_eq!(
            admit_payload(&request(Role::Jail, &payload, None), native(), &trust).err(),
            Some(DoorError::DynamicPayload)
        );
        assert!(admit_payload(&request(Role::Vmm, &payload, None), native(), &trust).is_ok());
    }

    #[test]
    fn the_signature_is_read_from_offset_zero() {
        let bytes = elf(native(), 4096);
        let text = sign(Role::Jail, &Sha256::digest(&bytes).into()).to_text();
        let fd = sig_fd(text.as_bytes());
        unsafe { libc::lseek(fd.as_raw_fd(), 30, libc::SEEK_SET) };
        assert_eq!(read_signature(fd.as_fd()).unwrap().to_text(), text);
        // Over the limit.
        let fd = sig_fd(&vec![b'a'; SIG_FILE_MAX + 1]);
        assert_eq!(read_signature(fd.as_fd()), Err(DoorError::SignatureRead));
        // At the limit: read, then refused by the parser.
        let fd = sig_fd(&vec![b'a'; SIG_FILE_MAX]);
        assert_eq!(read_signature(fd.as_fd()), Err(DoorError::SignatureFormat));
        // A pipe cannot pread.
        let mut p = [0; 2];
        assert_eq!(unsafe { libc::pipe2(p.as_mut_ptr(), libc::O_CLOEXEC) }, 0);
        let (r, w) = unsafe { (OwnedFd::from_raw_fd(p[0]), OwnedFd::from_raw_fd(p[1])) };
        assert_eq!(read_signature(r.as_fd()), Err(DoorError::SignatureRead));
        drop(w);
    }

    #[test]
    fn a_signed_jail_payload_runs_from_the_door_copy() {
        let bytes = elf(native(), 4096);
        let sha: [u8; 32] = Sha256::digest(&bytes).into();
        let payload = sealed(&bytes);
        let sig = sig_fd(sign(Role::Jail, &sha).to_text().as_bytes());
        let admitted = admit_payload(
            &request(Role::Jail, &payload, Some(&sig)),
            native(),
            &trusting(),
        )
        .unwrap();
        assert_eq!(
            admitted.admission,
            Admission::Signed {
                key: test_key().id,
                epoch: crate::EPOCH_MIN
            }
        );
        let ExecFd::Copy(copy) = &admitted.fd else {
            panic!("role jail runs the door's copy");
        };
        assert_ne!(copy.as_raw_fd(), payload.as_raw_fd());
        let link = std::fs::read_link(format!("/proc/self/fd/{}", copy.as_raw_fd())).unwrap();
        assert!(link.to_string_lossy().starts_with("/memfd:iii-jail"));
    }

    #[test]
    fn a_signed_vmm_payload_runs_from_the_caller_descriptor() {
        let bytes = elf(native(), 4096);
        let sha: [u8; 32] = Sha256::digest(&bytes).into();
        let payload = sealed(&bytes);
        let sig = sig_fd(sign(Role::Vmm, &sha).to_text().as_bytes());
        let admitted = admit_payload(
            &request(Role::Vmm, &payload, Some(&sig)),
            native(),
            &trusting(),
        )
        .unwrap();
        assert!(matches!(admitted.fd, ExecFd::Caller(fd) if fd == payload.as_raw_fd()));
    }

    #[test]
    fn a_pin_admits_without_reading_the_signature() {
        let bytes = elf(native(), 4096);
        let sha: [u8; 32] = Sha256::digest(&bytes).into();
        let payload = sealed(&bytes);
        let trust = TrustFile {
            keys: vec![],
            pins: vec![Pin {
                role: Role::Jail,
                sha256: sha,
            }],
        };
        // A descriptor that would refuse if read.
        let mut p = [0; 2];
        assert_eq!(unsafe { libc::pipe2(p.as_mut_ptr(), libc::O_CLOEXEC) }, 0);
        let (r, w) = unsafe { (OwnedFd::from_raw_fd(p[0]), OwnedFd::from_raw_fd(p[1])) };
        let admitted = admit_payload(&request(Role::Jail, &payload, Some(&r)), native(), &trust);
        assert_eq!(admitted.unwrap().admission, Admission::Pinned);
        let admitted = admit_payload(&request(Role::Jail, &payload, None), native(), &trust);
        assert_eq!(admitted.unwrap().admission, Admission::Pinned);
        // The pin is per role.
        let refused = admit_payload(&request(Role::Vmm, &payload, None), native(), &trust);
        assert_eq!(refused.unwrap_err(), DoorError::NoSignature);
        drop(w);
    }

    #[test]
    fn refusals_in_order() {
        let bytes = elf(native(), 4096);
        let sha: [u8; 32] = Sha256::digest(&bytes).into();
        let payload = sealed(&bytes);
        let try_sig = |role: Role, sig: &SignatureFile, trust: &TrustFile| {
            let fd = sig_fd(sig.to_text().as_bytes());
            admit_payload(&request(role, &payload, Some(&fd)), native(), trust).map(|a| a.admission)
        };
        assert_eq!(
            admit_payload(&request(Role::Jail, &payload, None), native(), &trusting()).unwrap_err(),
            DoorError::NoSignature
        );
        assert_eq!(
            try_sig(Role::Jail, &sign(Role::Vmm, &sha), &trusting()),
            Err(DoorError::SignatureRole)
        );
        assert_eq!(
            try_sig(Role::Jail, &sign(Role::Jail, &sha), &TrustFile::default()),
            Err(DoorError::UnknownKey)
        );
        assert_eq!(
            try_sig(Role::Jail, &sign(Role::Jail, &[0u8; 32]), &trusting()),
            Err(DoorError::BadSignature)
        );
        // Another payload under a good signature.
        let other = sealed(&elf(native(), 4097));
        let fd = sig_fd(sign(Role::Jail, &sha).to_text().as_bytes());
        assert_eq!(
            admit_payload(
                &request(Role::Jail, &other, Some(&fd)),
                native(),
                &trusting()
            )
            .unwrap_err(),
            DoorError::BadSignature
        );
        // The payload checks come before the signature.
        let unsealed = memfd(&bytes, 0o755, 0);
        let fd = sig_fd(sign(Role::Jail, &sha).to_text().as_bytes());
        for role in [Role::Jail, Role::Vmm] {
            assert_eq!(
                admit_payload(&request(role, &unsealed, Some(&fd)), native(), &trusting())
                    .unwrap_err(),
                DoorError::NotSealedMemfd
            );
        }
        let garbage = sig_fd(b"iii-sig v1\n");
        assert_eq!(
            admit_payload(
                &request(Role::Jail, &payload, Some(&garbage)),
                native(),
                &trusting()
            )
            .unwrap_err(),
            DoorError::SignatureFormat
        );
    }

    #[test]
    fn exec_rechecks_mode_and_arguments_before_anything() {
        let payload = sealed(&elf(native(), 4096));
        let admitted = || Admitted {
            fd: ExecFd::Caller(payload.as_raw_fd()),
            admission: Admission::Pinned,
        };
        let vmm = request(Role::Vmm, &payload, None);
        let jail = request(Role::Jail, &payload, None);
        assert_eq!(exec(admitted(), &vmm, &"run".into(), &[]), DoorError::Mode);
        assert_eq!(
            exec(admitted(), &vmm, &"__sealed-vmm".into(), &["x".into()]),
            DoorError::VmmArgs
        );
        assert_eq!(
            exec(admitted(), &jail, &"install".into(), &[]),
            DoorError::Mode
        );
    }

    #[test]
    fn this_test_process_has_an_environment() {
        assert!(!env_is_empty());
    }

    // End to end: a fresh copy of this test binary plays the door (it skips
    // the entry checks, which a test process cannot pass) and execs this
    // test binary again as the payload.

    const HELPER_ENV: &str = "III_DOOR_EXEC_HELPER";
    const MARK: &str = "PAYLOAD-SIDE-OK";

    /// A hex field of this thread's status. Not `/proc/self`: that is the
    /// first thread, which glibc's pthread_create briefly runs with every
    /// signal blocked while libtest starts a thread.
    fn status_field(name: &str) -> u64 {
        let text = std::fs::read_to_string("/proc/thread-self/status").unwrap();
        let line = text
            .lines()
            .find_map(|l| l.strip_prefix(name)?.strip_prefix(":\t"))
            .unwrap();
        u64::from_str_radix(line, 16).unwrap()
    }

    fn bit(sig: libc::c_int) -> u64 {
        1 << (sig - 1)
    }

    /// The door side, in a child started by [`run_helper`].
    #[test]
    fn door_side() {
        let Ok(case) = std::env::var(HELPER_ENV) else {
            return;
        };
        if std::env::args().next().as_deref() == Some("iii-jail") {
            return; // The payload side runs `payload_side` only.
        }
        // State the door must reset: one blocked and one ignored signal.
        unsafe {
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            libc::sigaddset(&mut set, libc::SIGUSR1);
            libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
            libc::signal(libc::SIGUSR2, libc::SIG_IGN);
        }
        let me = std::fs::read("/proc/self/exe").unwrap();
        let payload = match case.as_str() {
            "enoexec" => {
                let mut bytes = elf(native(), 4096);
                bytes[0] = 0; // Not ELF, not a script.
                sealed(&bytes)
            }
            _ => sealed(&me),
        };
        let sig = sig_fd(b"unused");
        let (p, s) = (payload.as_raw_fd(), sig.as_raw_fd());
        unsafe { libc::fcntl(p, libc::F_SETFD, 0) };
        unsafe { libc::fcntl(s, libc::F_SETFD, 0) };
        crate::entry::check_fds(p, Some(s)).unwrap();
        let size = payload::check_sealed(payload.as_fd()).unwrap();
        let (role, fd, mode, args): (Role, ExecFd, &str, Vec<OsString>) = match case.as_str() {
            "jail" => (
                Role::Jail,
                ExecFd::Copy(payload::private_copy(payload.as_fd(), size).unwrap()),
                "run",
                vec![
                    "exec::tests::payload_side".into(),
                    "--exact".into(),
                    "--nocapture".into(),
                    "--test-threads=1".into(),
                    format!("fds-{p}-{s}").into(),
                ],
            ),
            "vmm" => (Role::Vmm, ExecFd::Caller(p), "__sealed-vmm", vec![]),
            "enoexec" => (Role::Jail, ExecFd::Caller(p), "probe", vec![]),
            _ => std::process::exit(90),
        };
        let request = Request {
            role,
            payload_fd: p,
            signature_fd: Some(s),
        };
        let admitted = Admitted {
            fd,
            admission: Admission::Pinned,
        };
        let err = exec(admitted, &request, &mode.into(), &args);
        // Only a failed exec comes back: the signals are reset anyway.
        let reset = status_field("SigBlk") == 0 && status_field("SigIgn") == 0;
        std::process::exit(match (err, reset) {
            (DoorError::Exec(libc::ENOEXEC), true) => 40,
            (DoorError::Exec(_), _) => 41,
            _ => 42,
        });
    }

    /// The payload side: this test binary after the door's exec (role jail).
    #[test]
    fn payload_side() {
        if std::env::var(HELPER_ENV).as_deref() != Ok("jail") {
            return;
        }
        let args: Vec<String> = std::env::args().collect();
        assert_eq!(args[0], "iii-jail");
        assert_eq!(args[1], "run");
        let fds = args.iter().find_map(|a| a.strip_prefix("fds-")).unwrap();
        for fd in fds.split('-') {
            let fd: i32 = fd.parse().unwrap();
            // The door's payload and signature descriptors did not survive.
            assert_eq!(unsafe { libc::fcntl(fd, libc::F_GETFD) }, -1, "fd {fd}");
        }
        assert_eq!(status_field("SigBlk") & bit(libc::SIGUSR1), 0);
        assert_eq!(status_field("SigIgn") & bit(libc::SIGUSR2), 0);
        let exe = std::fs::read_link("/proc/self/exe").unwrap();
        assert!(
            exe.to_string_lossy().starts_with("/memfd:iii-jail"),
            "{exe:?}"
        );
        // Run from the 0100 copy: not dumpable (review H2).
        assert_ne!(unsafe { libc::prctl(libc::PR_GET_DUMPABLE, 0, 0, 0, 0) }, 1);
        println!("{MARK}");
    }

    fn run_helper(case: &str) -> std::process::Output {
        std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "exec::tests::door_side",
                "--exact",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(HELPER_ENV, case)
            .output()
            .unwrap()
    }

    #[test]
    fn exec_runs_the_jail_copy_with_a_clean_state() {
        let out = run_helper("jail");
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success() && stdout.contains(MARK),
            "{:?}\n{stdout}\n{}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        );
    }

    /// The vmm payload side. Role vmm passes no environment and a mode that
    /// no libtest filter can match, so no test can see the payload: this
    /// runs before `main` in every start of the test binary and acts only
    /// when argv[0] is the vmm payload's. It reports argv and the size of
    /// the initial environment block, from `/proc/self` (musl passes no
    /// arguments to `.init_array` functions).
    #[used]
    #[unsafe(link_section = ".init_array")]
    static VMM_PAYLOAD_SIDE: extern "C" fn() = vmm_payload_side;

    const VMM_MARK: &str = "VMM-PAYLOAD-SIDE";

    extern "C" fn vmm_payload_side() {
        let Ok(cmdline) = std::fs::read("/proc/self/cmdline") else {
            return;
        };
        let argv: Vec<&[u8]> = cmdline
            .strip_suffix(b"\0")
            .unwrap_or(&cmdline)
            .split(|&c| c == 0)
            .collect();
        if argv.first() != Some(&Role::Vmm.argv0().as_bytes()) {
            return;
        }
        let env = std::fs::read("/proc/self/environ").map_or(usize::MAX, |e| e.len());
        let args: Vec<String> = argv
            .iter()
            .map(|a| String::from_utf8_lossy(a).into_owned())
            .collect();
        let line = format!("{VMM_MARK} argv={args:?} env-bytes={env}\n");
        // SAFETY: write a buffer to stdout, then leave before `main`.
        unsafe {
            libc::write(1, line.as_ptr().cast(), line.len());
            libc::_exit(0);
        }
    }

    #[test]
    fn exec_runs_the_vmm_caller_descriptor_with_argc_two_and_no_environment() {
        // The door side runs with an environment (at least HELPER_ENV and
        // LD_PRELOAD): none of it may reach the vmm payload, which is a
        // dynamic glibc program under a profile whose exec is not secure.
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "exec::tests::door_side",
                "--exact",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(HELPER_ENV, "vmm")
            .env("LD_PRELOAD", "/nonexistent/iii-door-test.so")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        let want = format!(
            "{VMM_MARK} argv=[{:?}, \"__sealed-vmm\"] env-bytes=0",
            Role::Vmm.argv0()
        );
        assert!(
            out.status.success() && stdout.contains(&want),
            "{:?}\n{stdout}\n{}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        );
    }

    /// The door's own reading of an empty environment, in a child started
    /// with none ([`env_is_empty_reads_the_raw_environment`]).
    #[test]
    fn empty_env_side() {
        if !std::env::args().any(|a| a == "empty-env-probe") {
            return;
        }
        assert!(env_is_empty());
        assert_eq!(crate::entry::check_env(Role::Vmm, env_is_empty()), Ok(()));
        println!("{MARK}");
    }

    #[test]
    fn env_is_empty_reads_the_raw_environment() {
        let probe = |env: &[(&str, &str)]| {
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "exec::tests::empty_env_side",
                    "--exact",
                    "--nocapture",
                    "--test-threads=1",
                    "empty-env-probe",
                ])
                .env_clear()
                .envs(env.iter().copied())
                .output()
                .unwrap();
            out.status.success() && String::from_utf8_lossy(&out.stdout).contains(MARK)
        };
        assert!(probe(&[]));
        // One variable, even an empty one, makes the environment not empty.
        assert!(!probe(&[("A", "")]));
        assert!(!probe(&[("LD_PRELOAD", "/nonexistent/x.so")]));
    }

    #[test]
    fn a_failed_exec_returns_its_errno() {
        assert_eq!(run_helper("enoexec").status.code(), Some(40));
    }
}
