// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Owner: agent B1. The sealed VM on Hypervisor.framework (R8, design
//! section 3.3 with the S0 order). The boot owner (`install.rs`) keeps the
//! Linux flow (progress pipe, gate, release, reap); the VMM is
//! `__sealed-vmm` of this same build, spawned with
//! `sealed::platform::spawn_clean` (cdhash checked before it runs).
//!
//! VMM order in `vmm()`: `confine::deny_attach_first` (from `main`) →
//! `confine::watch_parent` → `confine::limits` → descriptor inventory and one
//! thread (before `enter()`; msb_krun adds ~65 pipes and 3 kqueues after) →
//! every input from held fds → `VmBuilder::build()` (opens the disk) →
//! `confine::apply_profile(VMM_PROFILE)` → `enter()`.
//!
//! The progress bytes are Linux's (`common/startup.rs`). Here each means:
//!
//! | Byte | macOS step |
//! |---|---|
//! | `c` | in place of `V`: root or a set-ID exec (refused) |
//! | `V` | the frame is valid; the init and the static kernel are in this build |
//! | `N` | parent watch armed and `getppid()` checked; limits; exactly the planned descriptors, stdio pipes, stderr /dev/null; one thread; then the watch thread runs |
//! | `U` `M` | none (no namespace, no maps) |
//! | `R` | the ports are unique unnamed stream sockets; output a write-only pipe; lower a regular file; workspace a folder |
//! | `T` `P` `K` `A` `Q` | none (no mount tree, no `/dev/kvm`, no procfs) |
//! | `I` | the lower disk is named by its held descriptor (`/dev/fd/N`) only |
//! | `W` | the workspace snapshot read from its held descriptor (every open before Seatbelt; files stay held) |
//! | `C` | the boot root (`/dev/root`) is served from memory |
//! | `L` | none (no capabilities to drop) |
//! | `S` | every export is made: the `folders` view (the proxy's `HELLO`) and the exact files' client, each on its held stream |
//! | `F` | `build()` done (it opened the disk), the held disk descriptor closed, Seatbelt (`sandbox_init`, `VMM_PROFILE`) on. In its place, a VMM failure byte names a failed `build()` |
//! | `H` | none (the filtered root) |
//! | `B` `X` | as on Linux: `enter()`, then the placement |
use super::common::{cmdline, config::Config, entry, grants};
use super::unsupported;
use iii_supervisor::{env_channel, sealed_gate};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::fs::{FileTypeExt, MetadataExt};

mod bootfs;
mod confine;
mod install;
mod ready;
mod snapshot;

pub(super) use confine::deny_attach_first;
pub(super) use install::install;
pub(super) use ready::{PROFILE_CHECK_MODE, profile_child, start_checks};

/// CoreFoundation sets this one variable in every process that loads it
/// (at load, before `main`), also after an exec with an empty environment.
/// The VMM's clean-exec check allows it and nothing else.
const CF_ENCODING: &str = "__CF_USER_TEXT_ENCODING";

/// The VMM's Seatbelt profile: deny default, an empty allow list (S0).
pub(super) const VMM_PROFILE: &str = include_str!("macos/vmm.sb");

unsafe extern "C" {
    fn csops(
        pid: libc::pid_t,
        ops: libc::c_uint,
        useraddr: *mut libc::c_void,
        usersize: libc::size_t,
    ) -> libc::c_int;
}

/// Design section 3.5, first failure wins: `kern.hv_support == 1`; this
/// process has `com.apple.security.hypervisor`; the embedded init and the
/// static kernel. Apple Silicon is the `sealed_hvf` cfg itself. The VMM
/// profile is a constant of this build (its unit test compiles it on the
/// Mac); at run time a refusal is the `F` stage. Checks 5 (both profiles
/// compile, in a short child) and 6 (the state folder rules) are
/// [`start_checks`], for `adapter::info` and the start, not the boot owner.
pub(super) fn prerequisites() -> io::Result<()> {
    // The one reading of `kern.hv_support` (agent D): `adapter::info`
    // and this check never disagree.
    if !crate::sandbox_daemon::boundary::hv_support() {
        return Err(unsupported(
            "this Mac has no Hypervisor.framework support (kern.hv_support is not 1)",
        ));
    }
    if !has_hypervisor_entitlement() {
        return Err(unsupported(
            "the adapter is not signed with the hardened runtime and exactly the \
             com.apple.security.hypervisor entitlement",
        ));
    }
    boot_assets()
}

fn boot_assets() -> io::Result<()> {
    if !iii_filesystem::init::has_init() {
        return Err(unsupported("this build has no embedded sealed guest init"));
    }
    crate::cli::firmware::static_kernel::require().map_err(unsupported)
}

/// This process runs with a valid signature, the hardened runtime
/// (`CS_RUNTIME`), and its XML entitlements (`CS_OPS_ENTITLEMENTS_BLOB`) are
/// exactly `com.apple.security.hypervisor` = `<true/>`: no other key (no
/// `disable-library-validation`, no `get-task-allow`, no JIT). Any doubt is
/// `false` (fail closed: no seal).
fn has_hypervisor_entitlement() -> bool {
    hardened_runtime() && entitlements().is_some_and(|xml| only_hypervisor(&xml))
}

/// `CS_OPS_STATUS` of this process has `CS_VALID` and `CS_RUNTIME`.
fn hardened_runtime() -> bool {
    runtime_flags(code_signing_status())
}

/// `CS_VALID` and `CS_RUNTIME` both set; no answer is `false`.
fn runtime_flags(status: Option<u32>) -> bool {
    const CS_VALID: u32 = 0x0000_0001;
    const CS_RUNTIME: u32 = 0x0001_0000;
    status.is_some_and(|flags| flags & (CS_VALID | CS_RUNTIME) == CS_VALID | CS_RUNTIME)
}

/// `CS_OPS_STATUS` of this process.
fn code_signing_status() -> Option<u32> {
    const CS_OPS_STATUS: libc::c_uint = 0;
    let mut flags: u32 = 0;
    // SAFETY: a writable u32 of its own size, for this process.
    let rc = unsafe {
        csops(
            libc::getpid(),
            CS_OPS_STATUS,
            (&mut flags as *mut u32).cast(),
            size_of::<u32>(),
        )
    };
    (rc == 0).then_some(flags)
}

/// This process's entitlements plist (XML), `None` if it has none.
fn entitlements() -> Option<String> {
    const CS_OPS_ENTITLEMENTS_BLOB: libc::c_uint = 7;
    // A blob header (magic, big-endian length), then the plist.
    let mut blob = vec![0u8; 64 * 1024];
    // SAFETY: a writable buffer of its own length, for this process.
    let rc = unsafe {
        csops(
            libc::getpid(),
            CS_OPS_ENTITLEMENTS_BLOB,
            blob.as_mut_ptr().cast(),
            blob.len(),
        )
    };
    if rc != 0 || blob[..4] != [0xfa, 0xde, 0x71, 0x71] {
        return None;
    }
    let len = u32::from_be_bytes([blob[4], blob[5], blob[6], blob[7]]) as usize;
    let xml = blob.get(8..len)?;
    String::from_utf8(xml.to_vec()).ok()
}

/// The plist's one dictionary holds exactly the hypervisor key, `<true/>`.
/// Whitespace between tags is ignored, never inside one; anything else
/// (another key, a nested value, a comment, a second dictionary) is `false`.
fn only_hypervisor(xml: &str) -> bool {
    const EXACT: &str = "<key>com.apple.security.hypervisor</key><true/>";
    let (Some(start), Some(end)) = (xml.find("<dict>"), xml.rfind("</dict>")) else {
        return false;
    };
    let Some(inner) = xml.get(start + "<dict>".len()..end) else {
        return false;
    };
    let parts: Vec<&str> = inner.split_whitespace().collect();
    parts
        .windows(2)
        .all(|w| w[0].ends_with('>') && w[1].starts_with('<'))
        && parts.concat() == EXACT
}

/// Writes one progress byte to the boot owner (stdout, a private pipe).
fn progress(stage: u8) -> io::Result<()> {
    let mut pipe = io::stdout().lock();
    pipe.write_all(&[stage])?;
    pipe.flush()
}

/// Bytes for steps that macOS does not have (see the table above).
fn no_op(stages: &[u8]) -> io::Result<()> {
    stages.iter().try_for_each(|&s| progress(s))
}

fn check(rc: libc::c_int) -> io::Result<()> {
    if rc < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn fstat(fd: RawFd) -> io::Result<std::fs::Metadata> {
    // F_DUPFD_CLOEXEC: a bad input is refused without taking ownership.
    // SAFETY: scalar fcntl; one thread here.
    let copy = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 3) };
    check(copy)?;
    // SAFETY: fcntl returned a fresh descriptor.
    unsafe { File::from_raw_fd(copy) }.metadata()
}

/// The `__sealed-vmm` exec on macOS. Never prints the private plan.
pub(super) fn vmm() -> io::Result<()> {
    if std::env::args_os().count() != 2 || std::env::vars_os().any(|(k, _)| k != CF_ENCODING) {
        return Err(unsupported("private VMM requires a clean exec"));
    }
    let mut header = [0u8; 4];
    let mut input = io::stdin().lock();
    input.read_exact(&mut header)?;
    let len = u32::from_be_bytes(header) as usize;
    let cfg = Config::decode(len, &mut input)?;
    drop(input);
    cfg.validate()?;
    enter(cfg)
}

/// The descriptors that `main` and the frame account for: stdio, the
/// parent watch and the planned ones. Nothing else is open.
fn inventory(cfg: &Config, watch: RawFd) -> io::Result<()> {
    let mut planned = cfg.fds();
    planned.extend([0, 1, 2, watch]);
    planned.sort_unstable();
    if confine::open_fds()? != planned {
        return Err(unsupported("unaccounted VMM descriptor"));
    }
    for fd in [0, 1] {
        if !fstat(fd)?.file_type().is_fifo() {
            return Err(unsupported("private setup pipe required"));
        }
    }
    let null = std::fs::metadata("/dev/null")?;
    let stderr = fstat(2)?;
    if !stderr.file_type().is_char_device() || stderr.rdev() != null.rdev() {
        return Err(unsupported("private VMM stderr must be /dev/null"));
    }
    if confine::threads()? != 1 {
        return Err(unsupported(
            "confinement requires a fresh single-threaded exec",
        ));
    }
    Ok(())
}

/// An unnamed `AF_UNIX` stream socket (a `socketpair` end).
fn unnamed_stream(fd: RawFd) -> io::Result<()> {
    let mut kind: libc::c_int = 0;
    let mut size = std::mem::size_of::<libc::c_int>() as libc::socklen_t;
    // SAFETY: a writable int of `size` bytes.
    check(unsafe {
        libc::getsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_TYPE,
            (&raw mut kind).cast(),
            &mut size,
        )
    })?;
    // SAFETY: scalar fcntl; a bad input is refused without taking it.
    let copy = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 3) };
    check(copy)?;
    // SAFETY: a fresh descriptor.
    let copy = std::os::unix::net::UnixStream::from(unsafe { OwnedFd::from_raw_fd(copy) });
    // `local_addr` fails for a socket that is not AF_UNIX.
    if kind != libc::SOCK_STREAM
        || !copy.local_addr()?.is_unnamed()
        || !copy.peer_addr()?.is_unnamed()
    {
        return Err(unsupported("sealed VMM ports must be private stream pairs"));
    }
    Ok(())
}

/// Every port is its own unnamed stream socket; the output a write-only
/// pipe; the lower disk a regular file; the workspace a folder.
fn validate_ports(cfg: &Config) -> io::Result<()> {
    let mut ports = std::collections::HashSet::new();
    for fd in [cfg.net, cfg.env, cfg.gate]
        .into_iter()
        .chain(cfg.folders)
        .chain(cfg.exact.iter().flat_map(|e| e.channels))
    {
        let st = fstat(fd)?;
        if !st.file_type().is_socket() || !ports.insert((st.dev(), st.ino())) {
            return Err(unsupported("aliased VMM ports"));
        }
        unnamed_stream(fd)?;
    }
    if let Some(exact) = &cfg.exact {
        // The owner's hello is already queued on the control lane, and
        // `Client::new` checks it. Only the byte lane must be idle.
        crate::sealed::exact_file::require_idle(exact.channels[1])?;
    }
    let st = fstat(cfg.output)?;
    // SAFETY: scalar fcntl.
    let mode = unsafe { libc::fcntl(cfg.output, libc::F_GETFL) };
    check(mode)?;
    if !st.file_type().is_fifo() || mode & libc::O_ACCMODE != libc::O_WRONLY {
        return Err(unsupported(
            "sealed output must be a private write-only pipe",
        ));
    }
    if !fstat(cfg.lower)?.is_file()
        || cfg
            .workspace
            .map(fstat)
            .transpose()?
            .is_some_and(|st| !st.is_dir())
    {
        return Err(unsupported("invalid staged disk or snapshot descriptor"));
    }
    Ok(())
}

fn enter(cfg: Config) -> io::Result<()> {
    // Checked in `main` (`deny_attach_first`); refused again if the exec
    // came another way.
    // SAFETY: scalar identity queries.
    if unsafe { libc::geteuid() == 0 || libc::getuid() != libc::geteuid() } {
        progress(b'c')?;
        return Err(unsupported("unprivileged host identity required"));
    }
    boot_assets()?;
    progress(b'V')?;
    let watch = confine::watch_parent(cfg.parent)?;
    // Room for one held descriptor per snapshot file.
    confine::limits(if cfg.workspace.is_some() {
        snapshot::MAX_ENTRIES
    } else {
        0
    })?;
    inventory(&cfg, watch.as_raw_fd())?;
    // From here a second thread runs: it ends the VMM with its parent.
    confine::exit_with_parent(watch)?;
    progress(b'N')?;
    no_op(b"UM")?;
    validate_ports(&cfg)?;
    progress(b'R')?;
    // No host folder stays this process's cwd (Linux: chroot).
    std::env::set_current_dir("/")?;
    no_op(b"TPKAQ")?;
    // msb_krun opens the disk by this name in `build()`, before Seatbelt:
    // `/dev/fd/N` dups the held descriptor, no host path is resolved.
    let lower = format!("/dev/fd/{}", cfg.lower);
    progress(b'I')?;
    // Every open of the snapshot happens now, before Seatbelt; then the
    // held folder descriptor closes (`snapshot.rs`).
    let workspace = cfg
        .workspace
        // SAFETY: fresh exec: this process owns the checked folder descriptor.
        .map(|fd| snapshot::Snapshot::read(unsafe { File::from_raw_fd(fd) }, &cfg.hidden))
        .transpose()?;
    if let Some(snapshot) = &workspace {
        confine::lower_nofile(snapshot.held())?;
    }
    progress(b'W')?;
    let root = bootfs::BootRoot::new(iii_filesystem::init::INIT_BYTES);
    progress(b'C')?;
    no_op(b"L")?;
    // The grant devices, before `build()` and Seatbelt. Each uses its held
    // stream only: no host path, no other open.
    let mut exports: Vec<grants::Export> = Vec::new();
    if let Some(fd) = cfg.folders {
        // SAFETY: the inventory and port checks proved this exec owns the
        // one stream at this number; nothing else takes it.
        let stream = unsafe { std::os::unix::net::UnixStream::from_raw_fd(fd) };
        exports.push(grants::folders_export(stream)?);
    }
    if let Some(e) = cfg.exact {
        // SAFETY: as above, for the two exact lanes.
        let [control, bytes] = e
            .channels
            .map(|fd| unsafe { std::os::unix::net::UnixStream::from_raw_fd(fd) });
        let modes = e
            .read_only
            .iter()
            .map(|&ro| {
                if ro {
                    iii_filesystem::GrantMode::ReadOnly
                } else {
                    iii_filesystem::GrantMode::ReadWrite
                }
            })
            .collect();
        let client = crate::sealed::exact_file::Client::new(e.generation, (control, bytes), modes)?;
        exports.push((sealed_gate::FILES_TAG.into(), client.export_set()?));
    }
    progress(b'S')?;
    // Keep SDK stdio on /dev/null. The bootstrap status pipe is consumed
    // before guest execution; it cannot confirm installation or release.
    let build_status = File::from(io::stdout().as_fd().try_clone_to_owned()?);
    // SAFETY: fresh exec: this process owns the validated connected fd.
    let net = unsafe { OwnedFd::from_raw_fd(cfg.net) };
    let builder = msb_krun::VmBuilder::new()
        .machine(|m| {
            m.vcpus(cfg.cpus)
                .memory_mib(cfg.mib as usize)
                .msb_metrics(false)
                .split_irqchip(true)
                .nested_virt(false)
                .balloon(false)
                .enable_inet_hijack(false)
        })
        // No `krunfw_path`: the kernel linked into this build (B2).
        .kernel(|k| k.init_path("/init.sealed.krun"))
        .disk(|d| {
            d.path(&lower)
                .format(msb_krun::DiskImageFormat::Raw)
                .read_only(true)
        })
        .fs(|f| f.tag("/dev/root").custom(Box::new(root)));
    let builder = match workspace {
        Some(snapshot) => builder.fs(|f| f.tag("workspace").custom(Box::new(snapshot))),
        None => builder,
    };
    let mut builder = builder
        .net(|n| n.mac(cfg.mac).unixstream(net))
        .console(|c| {
            c.disable_implicit()
                .port(sealed_gate::PORT_NAME, cfg.gate, cfg.gate)
                .port(env_channel::ENV_PORT_NAME, cfg.env, -1)
                // Output only: the guest never reads a byte from the host here.
                .port(sealed_gate::OUTPUT_PORT_NAME, -1, cfg.output)
        })
        .exec(|e| {
            e.path("/init.sealed.krun")
                .workdir("/")
                .envs(cmdline::guest_env(
                    &cfg.id, &cfg.cwd, cfg.mib, cfg.ip, cfg.gw,
                ))
        });
    for (tag, fs) in exports {
        builder = builder.fs(|f| f.tag(&tag).custom(fs));
    }
    // SAFETY: dup2 onto stdio; the status pipe has its own copy above.
    check(unsafe { libc::dup2(2, 0) })?;
    // SAFETY: as above.
    check(unsafe { libc::dup2(2, 1) })?;
    let built = match entry::build(builder) {
        Ok(built) => built,
        Err(entry::BuildFailed(byte)) => {
            // In the `F` slot: the boot owner names the build's stage.
            let _ = (&build_status).write_all(&[byte]);
            return Err(io::Error::other("sealed VM build failed"));
        }
    };
    // The disk is open in the VM now: drop the held source.
    // SAFETY: this exec owns the checked lower descriptor; nothing else
    // uses it after `build()`.
    drop(unsafe { OwnedFd::from_raw_fd(cfg.lower) });
    confine::apply_profile(VMM_PROFILE)?;
    progress_to(&build_status, b'F')?;
    progress_to(&build_status, b'H')?;
    entry::enter(built, build_status)
}

/// After stdout moved to /dev/null: a byte on the status pipe's own copy.
fn progress_to(mut status: &File, stage: u8) -> io::Result<()> {
    status.write_all(&[stage])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_entitlements_must_be_exactly_the_hypervisor() {
        let plist = |body: &str| format!("<?xml?><plist><dict>{body}</dict></plist>");
        let hv = "<key>com.apple.security.hypervisor</key>\n\t<true/>";
        assert!(only_hypervisor(&plist(hv)));
        // The file the release and the dev self-sign use.
        assert!(only_hypervisor(include_str!("../../../entitlements.plist")));
        for refused in [
            plist("<key>com.apple.security.hypervisor</key><false/>"),
            plist(""),
            "<plist><dict/></plist>".to_owned(),
            plist("<key>com.apple.security.hypervisor.x</key><true/>"),
            plist(&format!(
                "{hv}<key>com.apple.security.cs.disable-library-validation</key><true/>"
            )),
            plist(&format!(
                "<key>com.apple.security.get-task-allow</key><true/>{hv}"
            )),
            plist(&format!("{hv}<key>a</key><dict>{hv}</dict>")),
            plist(&format!("{hv}<!-- x -->")),
            "<key>com.apple.security.hypervisor</key><true/>".to_owned(),
            plist("<key>com.apple.security. hypervisor</key><true/>"),
            plist("<key>com.apple.security.hypervisor</key><true />"),
        ] {
            assert!(!only_hypervisor(&refused), "{refused}");
        }
    }

    #[test]
    fn the_runtime_needs_valid_and_hardened() {
        assert!(runtime_flags(Some(0x0001_0001)));
        assert!(runtime_flags(Some(0x0001_0001 | 0x0000_0300)));
        for refused in [None, Some(0), Some(0x0000_0001), Some(0x0001_0000)] {
            assert!(!runtime_flags(refused), "{refused:?}");
        }
    }

    /// A test build is signed by the linker only (no hardened runtime, no
    /// entitlement), so it gets no seal. A test of the VM command re-signs
    /// the test binary on disk (`ensure_macos_entitlements`); a later run of
    /// that same binary is runtime-signed. Either way the check agrees with
    /// the signature this process runs with.
    #[test]
    fn the_live_check_follows_the_signature() {
        let signed = hardened_runtime();
        assert!(code_signing_status().is_some());
        assert_eq!(
            has_hypervisor_entitlement(),
            signed && entitlements().is_some_and(|xml| only_hypervisor(&xml))
        );
        if !signed {
            assert!(!has_hypervisor_entitlement());
            assert!(prerequisites().is_err());
        }
    }

    /// A tiny EROFS root: the folders the sealed init expects.
    #[cfg(feature = "integration-vm")]
    fn tiny_lower(dir: &std::path::Path, extra: &[(&str, bool)]) -> File {
        let tar_file = dir.join("lower.tar");
        let mut tar = tar::Builder::new(File::create(&tar_file).unwrap());
        for name in [
            "./",
            "bin",
            "dev",
            "etc",
            "proc",
            "run",
            "sys",
            "tmp",
            "var",
            "var/tmp",
            "workspace",
        ] {
            let mut h = tar::Header::new_gnu();
            h.set_entry_type(tar::EntryType::Directory);
            h.set_size(0);
            h.set_mode(0o755);
            h.set_uid(0);
            h.set_gid(0);
            h.set_mtime(0);
            tar.append_data(&mut h, name, &b""[..]).unwrap();
        }
        // `(name, is a folder)`: the grants' mount points.
        for &(name, dir) in extra {
            let mut h = tar::Header::new_gnu();
            h.set_entry_type(if dir {
                tar::EntryType::Directory
            } else {
                tar::EntryType::Regular
            });
            h.set_size(0);
            h.set_mode(if dir { 0o755 } else { 0o644 });
            h.set_uid(0);
            h.set_gid(0);
            h.set_mtime(0);
            tar.append_data(&mut h, name, &b""[..]).unwrap();
        }
        tar.finish().unwrap();
        let out = dir.join("lower.erofs");
        crate::cli::erofs::build_erofs_from_tar(
            File::open(&tar_file).unwrap(),
            &out,
            &dir.join("spool"),
            &[],
            &|| false,
        )
        .unwrap();
        File::open(out).unwrap()
    }

    /// The boot owner's part, played by this test (`install.rs` is the real
    /// one): the planned descriptors stay open in a plain exec of the signed
    /// adapter's `__sealed-vmm`; the frame on stdin; every progress byte to
    /// the placement; then the gate plan, whose `I` is the guest init's own
    /// word. With `SEALED_TEST_PIDFILE` the VMM's pid goes there and the
    /// test holds the VM `SEALED_TEST_HOLD` seconds for the outside checks
    /// (`sandbox_check`, `lsof`, a ptrace probe, a kill of this process).
    #[cfg(feature = "integration-vm")]
    #[test]
    #[ignore = "needs a signed adapter on Apple Silicon: SEALED_TEST_ADAPTER"]
    fn the_adapter_boots_a_sealed_vm_under_seatbelt() {
        boot_with(VmGrants::default());
    }

    /// The grant devices of a sealed VM (C2), as the boot owner passes them.
    #[cfg(feature = "integration-vm")]
    #[derive(Default)]
    struct VmGrants {
        folders: Option<std::os::unix::net::UnixStream>,
        exact: Option<([std::os::unix::net::UnixStream; 2], [u8; 32], Vec<bool>)>,
        specs: Vec<sealed_gate::MountSpec>,
        lower: Vec<(&'static str, bool)>,
        /// A VMM that must fail before this progress byte; `None`: it boots.
        fails_before: Option<u8>,
        /// The boot owner's part after the VMM's kill and reap.
        after_reap: Option<Box<dyn FnOnce()>>,
    }

    /// One folder (writable) and one exact file (writable) reach the guest
    /// through the VMM under Seatbelt: the guest init mounts each entry
    /// only when its view answers (a TreeFs lookup through the folder
    /// proxy, an exact-file stat through the owner), and checks its kind.
    #[cfg(feature = "integration-vm")]
    #[test]
    #[ignore = "needs a signed adapter on Apple Silicon: SEALED_TEST_ADAPTER"]
    fn the_vmm_serves_folders_and_exact_files_under_seatbelt() {
        use iii_supervisor::sealed_gate::{FILES_TAG, FOLDERS_TAG, MountSpec};
        let host = tempfile::tempdir().unwrap();
        let folder = host.path().canonicalize().unwrap().join("folder");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("hello"), b"hi").unwrap();
        let (view, _manager, _served) =
            crate::folder_proxy::test_proxy(&[(folder.as_path(), false)]);
        let file = tempfile::tempfile().unwrap();
        let generation = [7; 32];
        let (owner, (control, bytes)) = crate::sealed::exact_file::Owner::new(
            generation,
            vec![(file, iii_filesystem::GrantMode::ReadWrite)],
        )
        .unwrap();
        owner.end_on_frame().unwrap();
        // The boot owner's own copy of the lanes, for the END after the reap.
        let copy = (control.try_clone().unwrap(), bytes.try_clone().unwrap());
        let spec = |tag: &str, path: &str, file| MountSpec {
            tag: tag.into(),
            guest_path: path.into(),
            file,
            read_only: false,
            entry: Some(0),
        };
        boot_with(VmGrants {
            folders: Some(view),
            exact: Some(([control, bytes], generation, vec![false])),
            specs: vec![
                spec(FOLDERS_TAG, "/data", false),
                spec(FILES_TAG, "/srv/f", true),
            ],
            lower: vec![("data", true), ("srv", true), ("srv/f", false)],
            fails_before: None,
            // The guest used the file's lanes; after a kill of the VMM, the
            // END still proves an orderly end.
            after_reap: Some(Box::new(move || {
                assert!(crate::sealed::exact_file::prove_end(&generation, &copy));
            })),
        });
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !owner.ended_by_itself() {
            assert!(std::time::Instant::now() < until, "owner still serving");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(
            !*owner.failure_signal().borrow(),
            "an orderly end is no loss"
        );
        owner.drain().unwrap();
    }

    /// A revoked proxy is no device: the VMM ends before `S`, so before
    /// `build()` and any guest (on the Mac: at `R`, its closed socket is
    /// no port; a live but revoked one fails the view's `HELLO`).
    #[cfg(feature = "integration-vm")]
    #[test]
    #[ignore = "needs a signed adapter on Apple Silicon: SEALED_TEST_ADAPTER"]
    fn a_revoked_proxy_stops_the_vmm_before_any_guest() {
        let host = tempfile::tempdir().unwrap();
        let folder = host.path().canonicalize().unwrap();
        let (view, manager, served) = crate::folder_proxy::test_proxy(&[(folder.as_path(), true)]);
        drop(manager);
        served.join().unwrap().unwrap();
        boot_with(VmGrants {
            folders: Some(view),
            fails_before: Some(b'S'),
            ..VmGrants::default()
        });
    }

    /// Every progress byte of a VMM that boots.
    #[cfg(feature = "integration-vm")]
    const FULL: &str = "VNUMRTPKAQIWCLSFHBX";

    #[cfg(feature = "integration-vm")]
    fn boot_with(grants: VmGrants) {
        use crate::sealed::platform;
        use std::os::unix::process::CommandExt;
        use std::process::{Command, Stdio};
        let adapter = std::env::var_os("SEALED_TEST_ADAPTER").expect("SEALED_TEST_ADAPTER");
        let dir = tempfile::tempdir().unwrap();
        let lower = tiny_lower(dir.path(), &grants.lower);
        // A workspace snapshot: the guest mounts it at the gate plan.
        let source = dir.path().join("source");
        std::fs::create_dir_all(source.join("src")).unwrap();
        std::fs::write(source.join("src/main.txt"), b"snapshot").unwrap();
        let workspace = File::open(&source).unwrap();
        let (net, _net) = platform::stream_pair().unwrap();
        let (gate, host_gate) = platform::stream_pair().unwrap();
        let (env, mut host_env) = platform::stream_pair().unwrap();
        // The read end stays open: the guest's output port has a reader.
        let (_output_read, output) = platform::pipe().unwrap();
        let id = "0123456789abcdef0123456789abcdef";
        let cfg = Config {
            id: id.into(),
            parent: std::process::id() as i32,
            mib: 256,
            cpus: 1,
            cwd: "/".into(),
            mac: [0x02, 0, 0, 0, 0, 1],
            ip: [100, 96, 0, 2].into(),
            gw: [100, 96, 0, 1].into(),
            net: net.as_raw_fd(),
            gate: gate.as_raw_fd(),
            env: env.as_raw_fd(),
            output: output.as_raw_fd(),
            hidden: vec![],
            lower: lower.as_raw_fd(),
            workspace: Some(workspace.as_raw_fd()),
            exact: grants.exact.as_ref().map(|(lanes, generation, read_only)| {
                super::grants::ExactFds {
                    channels: [lanes[0].as_raw_fd(), lanes[1].as_raw_fd()],
                    generation: *generation,
                    read_only: read_only.clone(),
                }
            }),
            folders: grants.folders.as_ref().map(AsRawFd::as_raw_fd),
        };
        cfg.validate().unwrap();
        let frame = cfg.encode().unwrap();
        let keep = cfg.fds();
        let mut cmd = Command::new(&adapter);
        cmd.arg(crate::cli::sealed_vm::VMM_MODE)
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        // SAFETY: only fcntl between fork and exec.
        unsafe {
            cmd.pre_exec(move || {
                for &fd in &keep {
                    if libc::fcntl(fd, libc::F_SETFD, 0) != 0 {
                        return Err(io::Error::last_os_error());
                    }
                }
                Ok(())
            });
        }
        let mut child = {
            // No other spawn of this process sees the planned fds open.
            let _lock = platform::fd_lock();
            cmd.spawn().unwrap()
        };
        drop((
            net,
            gate,
            env,
            output,
            lower,
            workspace,
            grants.folders,
            grants.exact,
        ));
        let mut input = child.stdin.take().unwrap();
        input
            .write_all(&(frame.len() as u32).to_be_bytes())
            .unwrap();
        input.write_all(&frame).unwrap();
        drop(input);
        let mut progress = Vec::new();
        let _ = child
            .stdout
            .take()
            .unwrap()
            .take(32)
            .read_to_end(&mut progress);
        let status = child.try_wait().unwrap();
        if let Some(stage) = grants.fails_before {
            let seen = String::from_utf8_lossy(&progress);
            assert!(
                FULL.starts_with(&*seen) && !progress.contains(&stage),
                "progress {seen}"
            );
            assert!(!child.wait().unwrap().success());
            return;
        }
        assert_eq!(
            String::from_utf8_lossy(&progress),
            FULL,
            "VMM status {status:?}"
        );
        // The guest's own words: the env frame, then the gate plan.
        let argv = iii_supervisor::sealed_gate::encode_argv(&["/bin/true".into()]).unwrap();
        env_channel::write_frame(
            &mut host_env,
            &[(iii_supervisor::sealed_gate::ARGV_ENV.into(), argv)],
        )
        .unwrap();
        host_gate
            .set_read_timeout(Some(std::time::Duration::from_secs(90)))
            .unwrap();
        // F2 order: the folders, the exact files, then the snapshot.
        let mut specs = grants.specs;
        specs.push(sealed_gate::MountSpec::source_snapshot());
        let installed = sealed_gate::HostGate::install(&host_gate, id, &specs);
        let pid = child.id();
        eprintln!(
            "VMM pid {pid}: gate install {:?}",
            installed.as_ref().map(|_| "I")
        );
        if let Some(file) = std::env::var_os("SEALED_TEST_PIDFILE") {
            std::fs::write(file, pid.to_string()).unwrap();
            let hold = std::env::var("SEALED_TEST_HOLD")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            std::thread::sleep(std::time::Duration::from_secs(hold));
        }
        let _gate = installed.unwrap();
        let _ = child.kill();
        let _ = child.wait();
        if let Some(after) = grants.after_reap {
            after();
        }
    }

    #[test]
    fn the_profile_is_the_s0_profile() {
        let rules: String = VMM_PROFILE
            .lines()
            .filter(|l| !l.trim_start().starts_with(';'))
            .collect();
        assert_eq!(
            rules,
            "(version 1)(deny default)(deny process-info*)(deny process-info-codesignature)"
        );
    }
}
