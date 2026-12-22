//! Dedicated managed VM path. The async boot owner keeps the network policy,
//! journal and gate. The VMM subprocess receives only connected guest-facing
//! ports and the objects for this run. Never delegate to ordinary `__vm-boot`.
//!
//! R8: on macOS (`sealed_hvf`) the boot owner's side and the VMM are
//! `macos.rs`.
use crate::sealed::{boot_plan::BootPlan, handoff::ReceivedGrants, runtime::InstalledBackend};
use iii_network::seal::SealJournal;
use std::io;
use std::sync::Arc;

use crate::sealed::control::StartupFailure;
use crate::sealed::control::VmStage;

// Scoped to one polled install future, not a process/thread-global last error.
// Preflight also runs outside installation; feature selection records nothing.
tokio::task_local! { static STAGE: std::cell::Cell<Option<VmStage>>; }

#[cfg(any(sealed_vmm_abi, sealed_hvf))]
fn attempting(stage: VmStage) {
    let _ = STAGE.try_with(|slot| slot.set(Some(stage)));
}

pub(super) async fn observe_install<T>(
    install: impl Future<Output = Result<T, StartupFailure>>,
) -> Result<T, StartupFailure> {
    STAGE
        .scope(std::cell::Cell::new(None), async {
            install.await.map_err(|failure| match failure {
                // Typed before any exec: no stage reached says more.
                StartupFailure::RootStep(_)
                | StartupFailure::GuestCommandLine
                | StartupFailure::Destination { .. } => failure,
                _ => STAGE.with(|slot| slot.get().map(StartupFailure::VmStage).unwrap_or(failure)),
            })
        })
        .await
}

// OS-free parts of the sealed VM, shared by the KVM and HVF VMMs.
#[cfg(any(sealed_vmm_abi, sealed_hvf))]
mod common;
#[cfg(sealed_vmm_abi)]
mod linux;
// The HVF boot owner and VMM (R8).
#[cfg(sealed_hvf)]
mod macos;

fn unsupported(s: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, s.into())
}

fn prerequisites() -> io::Result<()> {
    #[cfg(sealed_vmm_abi)]
    {
        linux::prerequisites()
    }
    #[cfg(sealed_hvf)]
    {
        macos::prerequisites()
    }
    #[cfg(not(any(sealed_vmm_abi, sealed_hvf)))]
    Err(unsupported(if cfg!(target_os = "linux") {
        "no sealed VMM syscall profile for this Linux ABI"
    } else {
        "sealed VMM requires an atomic private descriptor handoff and confined device view on this platform"
    }))
}

/// The first prerequisite that fails, or `None` when the VM can run here.
/// On Linux the last prerequisite is `cgroup::delegated()`, with its own
/// text; then, on a host that restricts user namespaces, the signed door
/// must run this adapter as the VMM (the reason a start would give, G4).
pub(crate) fn unavailable() -> Option<String> {
    if let Err(e) = prerequisites() {
        return Some(e.to_string());
    }
    #[cfg(sealed_vmm_abi)]
    {
        linux::door_unavailable()
    }
    // macOS: design 3.5 checks 5 (both Seatbelt profiles compile) and 6
    // (the adapter state folder rules).
    #[cfg(sealed_hvf)]
    {
        macos::start_checks()
    }
    #[cfg(not(any(sealed_vmm_abi, sealed_hvf)))]
    None
}

pub(crate) async fn install(
    plan: BootPlan,
    grants: ReceivedGrants,
    journal: Arc<SealJournal>,
) -> io::Result<Box<dyn InstalledBackend>> {
    if plan.selected != crate::wire::SealBoundary::Vm {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "wrong sealed boot boundary",
        ));
    }
    // The VM checks its prerequisites after it holds its end proof.
    #[cfg(sealed_vmm_abi)]
    {
        linux::install(plan, grants, journal).await
    }
    #[cfg(sealed_hvf)]
    {
        macos::install(plan, grants, journal).await
    }
    #[cfg(not(any(sealed_vmm_abi, sealed_hvf)))]
    {
        let _ = (grants, journal);
        prerequisites()?;
        Err(unsupported("sealed VMM unavailable on this platform"))
    }
}

/// The VMM's mode: `argv[1]` of the signed door's role `vmm`
/// (`iii_door::role::VMM_MODES`) and of the direct exec.
pub(crate) const VMM_MODE: &str = "__sealed-vmm";

#[cfg(target_os = "linux")]
fn is_vmm(arg1: Option<&std::ffi::OsStr>) -> bool {
    arg1 == Some(std::ffi::OsStr::new(VMM_MODE))
}

/// `main`'s first statement. The VMM exec is not dumpable before any other
/// work: after the door's exec no process of the same user can attach to it
/// or read its memory (design section 12, review H2). Only its namespace
/// step opens a short window again (`confined::enter_user_ns_scoped_dumpable`).
/// Then its stderr is /dev/null: the boot owner's stderr pipe carries only
/// the door's own refusal line, and the VMM never blocks on it. It exits if
/// the kernel does not confirm either.
#[cfg(target_os = "linux")]
pub(crate) fn undumpable_first() {
    if !undumpable_if_vmm(std::env::args_os().nth(1).as_deref()) {
        std::process::exit(1);
    }
}

/// For the VMM mode: not dumpable, confirmed, then stderr on /dev/null.
/// `false` only when that fails. Raw syscalls only.
#[cfg(target_os = "linux")]
fn undumpable_if_vmm(arg1: Option<&std::ffi::OsStr>) -> bool {
    // SAFETY: scalar prctls; `quiet_stderr` is raw syscalls on fd 2.
    !is_vmm(arg1)
        || unsafe {
            libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) == 0
                && libc::prctl(libc::PR_GET_DUMPABLE, 0, 0, 0, 0) == 0
                && quiet_stderr()
        }
}

/// fd 2 on /dev/null, inherited by nothing else.
///
/// # Safety
/// Raw syscalls that replace fd 2; call before any other code uses it.
#[cfg(target_os = "linux")]
unsafe fn quiet_stderr() -> bool {
    // SAFETY: open, dup2, fcntl and close on descriptors this function owns.
    unsafe {
        let null = libc::open(c"/dev/null".as_ptr(), libc::O_WRONLY | libc::O_CLOEXEC);
        if null < 0 {
            return false;
        }
        if null == 2 {
            // fd 2 was closed: the new descriptor is fd 2 itself.
            return libc::fcntl(2, libc::F_SETFD, 0) == 0;
        }
        let moved = libc::dup2(null, 2) == 2;
        libc::close(null);
        moved
    }
}

/// macOS: `main`'s first statement. For the VMM exec, `PT_DENY_ATTACH`,
/// stderr on /dev/null, no root and no set-ID (P34, P35); it exits if a
/// step fails. Every other mode runs on, unchanged.
#[cfg(sealed_hvf)]
pub(crate) fn undumpable_first() {
    if !macos::deny_attach_first(std::env::args_os().nth(1).as_deref()) {
        std::process::exit(1);
    }
}

#[cfg(sealed_hvf)]
pub(crate) fn try_vmm_early() -> Option<i32> {
    let mode = std::env::args_os().nth(1);
    // The short child of design 3.5 check 5 (`macos::start_checks`).
    if mode.as_deref() == Some(std::ffi::OsStr::new(macos::PROFILE_CHECK_MODE)) {
        // One argument only: any more is no profile (refused).
        let kind = std::env::args_os()
            .nth(2)
            .filter(|_| std::env::args_os().nth(3).is_none());
        return Some(macos::profile_child(kind.as_deref()));
    }
    if mode.as_deref() != Some(std::ffi::OsStr::new(VMM_MODE)) {
        return None;
    }
    // Never print the private plan, arguments, paths, environment or errors.
    Some(if macos::vmm().is_ok() { 0 } else { 1 })
}

#[cfg(target_os = "linux")]
pub(crate) fn try_vmm_early() -> Option<i32> {
    if !is_vmm(std::env::args_os().nth(1).as_deref()) {
        return None;
    }
    #[cfg(sealed_vmm_abi)]
    let result = linux::vmm();
    #[cfg(not(sealed_vmm_abi))]
    let result: io::Result<()> = Err(unsupported(
        "no sealed VMM syscall profile for this Linux ABI",
    ));
    // Never print the private plan, arguments, paths, environment or serde errors.
    Some(if result.is_ok() { 0 } else { 1 })
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    /// `main` makes the VMM exec undumpable before anything else: before the
    /// capability drop, the env capture and the VMM's own entry checks.
    #[test]
    fn main_starts_with_the_undumpable_step() {
        let main = include_str!("../main.rs");
        let body = main
            .split_once("fn main() -> anyhow::Result<()> {\n")
            .expect("fn main")
            .1;
        let first = body
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty() && !l.starts_with("//") && !l.starts_with("#["))
            .unwrap();
        assert_eq!(first, "sandbox_libkrun::cli::undumpable_first();");
        let at = |s: &str| body.find(s).unwrap_or_else(|| panic!("{s}"));
        assert!(at("undumpable_first()") < at("drop_inherited_capabilities()"));
        assert!(at("drop_inherited_capabilities()") < at("try_vmm_early()"));
    }

    /// In a forked child (raw syscalls only): its dumpable flag after the step.
    fn dumpable_after(arg1: Option<&'static str>) -> i32 {
        // SAFETY: the child runs two prctls and `_exit`.
        let pid = unsafe { libc::fork() };
        assert!(pid >= 0);
        if pid == 0 {
            let done = undumpable_if_vmm(arg1.map(OsStr::new));
            let flag = unsafe { libc::prctl(libc::PR_GET_DUMPABLE, 0, 0, 0, 0) };
            unsafe { libc::_exit(if done { flag } else { 9 }) };
        }
        let mut status = 0;
        assert_eq!(unsafe { libc::waitpid(pid, &mut status, 0) }, pid);
        assert!(libc::WIFEXITED(status));
        libc::WEXITSTATUS(status)
    }

    /// In a forked child whose fd 2 is a pipe: whether fd 2 is /dev/null
    /// after the step (0 yes, 1 no, 9 the step failed).
    fn stderr_null_after(arg1: Option<&'static str>) -> i32 {
        // SAFETY: the child makes raw syscalls only and `_exit`s.
        let pid = unsafe { libc::fork() };
        assert!(pid >= 0);
        if pid == 0 {
            unsafe {
                let mut pipe = [0; 2];
                if libc::pipe(pipe.as_mut_ptr()) != 0 || libc::dup2(pipe[1], 2) != 2 {
                    libc::_exit(8);
                }
                if !undumpable_if_vmm(arg1.map(OsStr::new)) {
                    libc::_exit(9);
                }
                let (mut fd2, mut null) = (std::mem::zeroed::<libc::stat>(), std::mem::zeroed());
                let same = libc::fstat(2, &mut fd2) == 0
                    && libc::stat(c"/dev/null".as_ptr(), &mut null) == 0
                    && fd2.st_mode & libc::S_IFMT == libc::S_IFCHR
                    && fd2.st_rdev == null.st_rdev;
                libc::_exit(if same { 0 } else { 1 });
            }
        }
        let mut status = 0;
        assert_eq!(unsafe { libc::waitpid(pid, &mut status, 0) }, pid);
        assert!(libc::WIFEXITED(status));
        libc::WEXITSTATUS(status)
    }

    /// Through the door, the VMM's stderr is the boot owner's pipe for the
    /// door's refusal line: the VMM moves its own to /dev/null at once.
    #[test]
    fn only_the_vmm_exec_moves_its_stderr_to_null() {
        assert_eq!(stderr_null_after(Some(VMM_MODE)), 0);
        for other in [None, Some("__sealed-boot"), Some("serve")] {
            assert_eq!(stderr_null_after(other), 1, "{other:?}");
        }
    }

    #[test]
    fn only_the_vmm_exec_becomes_undumpable() {
        assert_eq!(dumpable_after(Some(VMM_MODE)), 0);
        for other in [
            None,
            Some("__sealed-boot"),
            Some("__sealed-vmm "),
            Some("serve"),
        ] {
            assert_eq!(dumpable_after(other), 1, "{other:?}");
        }
    }
}
