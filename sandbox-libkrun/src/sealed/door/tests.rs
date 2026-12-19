use super::*;
use std::os::unix::fs::PermissionsExt;

const VECTORS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/crates/iii-door/tests/vectors");

fn vector(name: &str) -> Vec<u8> {
    std::fs::read(format!("{VECTORS}/{name}")).unwrap()
}

#[test]
fn argv_follows_the_door_grammar() {
    let args = exec_args(Role::Jail, 5, None, "run", &["--ctl-fd".into(), "3".into()]);
    assert_eq!(args, ["v1", "jail", "5", "-", "--", "run", "--ctl-fd", "3"]);
    assert_eq!(
        check_args(Role::Vmm, 7, Some(8)),
        ["v1", "check", "vmm", "7", "8"]
    );
}

#[test]
fn only_apparmor_with_the_userns_restriction_needs_the_door() {
    assert!(restricted(Some("Y"), Some("1")));
    for (enabled, restrict) in [
        (Some("N"), Some("1")),
        (Some("Y"), Some("0")),
        (None, Some("1")),
        (Some("Y"), None),
        (None, None),
    ] {
        assert!(!restricted(enabled, restrict), "{enabled:?} {restrict:?}");
    }
}

/// Each `check` token gives its reason; the dumpable token names the
/// sysctl only when it is 1.
#[test]
fn each_token_maps_to_its_reason() {
    use DoorUnready::*;
    for (token, want) in [
        ("epoch", AdapterRevoked),
        ("unknown-key", KeyNotTrusted),
        ("pin-mismatch", PinnedBuildDiffers),
        ("no-signature", SignatureMissing),
        ("sig-read", SignatureMissing),
        ("sig-format", SignatureMissing),
        ("sig-role", SignatureMissing),
        ("sig-arch", SignatureMissing),
        ("bad-signature", SignatureMissing),
        ("memfd-noexec", MemfdNoexec),
        ("payload-noexec", MemfdNoexec),
        ("seccomp", Seccomp),
        ("trust-file", UnsafeInstall),
        ("dumpable", UnsafeInstall),
    ] {
        assert_eq!(classify(token, false), want, "{token}");
    }
    assert_eq!(classify("dumpable", true), SuidDumpable);
}

/// A token the map does not name keeps its exact text (the vm part's
/// serde mirror round-trips it); any other text is `unknown`.
#[test]
fn an_unnamed_token_is_kept_as_refused() {
    let named = [
        "epoch",
        "unknown-key",
        "pin-mismatch",
        "no-signature",
        "sig-read",
        "sig-format",
        "sig-role",
        "sig-arch",
        "bad-signature",
        "memfd-noexec",
        "payload-noexec",
        "seccomp",
        "trust-file",
        "dumpable",
    ];
    for token in KNOWN_TOKENS.iter().filter(|t| !named.contains(t)) {
        assert_eq!(
            DoorUnready::from_check_token(token),
            DoorUnready::Refused(token),
            "{token}"
        );
    }
    assert_eq!(
        DoorUnready::from_check_token("made up"),
        DoorUnready::Refused("unknown")
    );
    for token in SIGNATURE_TOKENS {
        assert!(KNOWN_TOKENS.contains(token), "{token}");
    }
}

#[test]
fn the_token_is_read_from_the_door_line() {
    assert_eq!(
        token_of(b"iii-door: unknown-key: the signing key is not trusted by this door\n"),
        Some("unknown-key")
    );
    assert_eq!(
        token_of(b"noise\niii-door: seccomp: a seccomp filter is attached: start it\n"),
        Some("seccomp")
    );
    assert_eq!(token_of(b"segfault\n"), None);
    assert_eq!(token_of(b"\xff\xfe"), None);
}

fn every_reason() -> Vec<DoorUnready> {
    use DoorUnready::*;
    vec![
        NoDoorInBuild,
        Absent,
        UnsafeInstall,
        V1Leftovers,
        DoorTooOld,
        AdapterRevoked,
        KeyNotTrusted,
        PinnedBuildDiffers,
        SignatureMissing,
        MemfdNoexec,
        SuidDumpable,
        Seccomp,
        PayloadTooLarge(463),
        Refused("not-native"),
    ]
}

#[test]
fn each_reason_names_its_remedy() {
    use DoorUnready::*;
    let folder = "/opt/iii/adapter";
    for dev in [false, true] {
        let t = |r: DoorUnready| r.text(folder, dev);
        let trust = if dev { " --trust-dev-key" } else { "" };
        assert_eq!(
            t(Absent),
            format!("root step needed: sudo /opt/iii/adapter/iii-door install{trust}")
        );
        for (reason, what) in [
            (
                UnsafeInstall,
                "the installed door is not root-owned or is writable",
            ),
            (V1Leftovers, "the v1 root step is installed"),
            (DoorTooOld, "the installed door is too old"),
            (KeyNotTrusted, "the door does not trust this adapter's key"),
        ] {
            assert_eq!(
                t(reason),
                format!(
                    "root step needed again: {what}: sudo /opt/iii/adapter/iii-door install{trust}"
                )
            );
        }
        assert_eq!(
            t(PinnedBuildDiffers),
            "root step needed again: the pinned build differs: sudo \
             /opt/iii/adapter/iii-door install --trust-build /opt/iii/adapter"
        );
        assert_eq!(
            t(SignatureMissing),
            "the adapter's signature is missing or bad: reinstall the adapter"
        );
        assert!(t(AdapterRevoked).ends_with("upgrade the adapter"));
        assert!(t(MemfdNoexec).starts_with("vm.memfd_noexec=2"));
        assert!(t(SuidDumpable).starts_with("fs.suid_dumpable=1"));
        assert!(t(Seccomp).contains("seccomp filter"));
        assert_eq!(
            t(Refused("not-native")),
            "the installed door refused: not-native"
        );
        assert!(t(NoDoorInBuild).contains("no embedded iii-door"));
    }
}

/// D3: a release build never points at the dev key, whatever the reason.
#[test]
fn a_release_text_never_names_the_dev_key() {
    for reason in every_reason() {
        assert!(
            !reason.text("/x", false).contains("--trust-dev-key"),
            "{reason:?}"
        );
    }
    if !DEV_SIGN {
        for reason in every_reason() {
            assert!(!reason.reason(Path::new("/x")).contains("--trust-dev-key"));
        }
    }
}

/// No reason is cut: with the placeholder folder and the dev flag, every
/// text fits the cap after the longest caller prefix (`jail: `), so a
/// command in it is always whole.
#[test]
fn no_reason_is_cut_after_the_placeholder() {
    let mut all = every_reason();
    all.extend(
        KNOWN_TOKENS
            .iter()
            .map(|t| DoorUnready::from_check_token(t)),
    );
    for reason in all {
        let text = reason.text(FOLDER_PLACEHOLDER, true);
        assert!(
            text.chars().count() <= REASON_MAX - "jail: ".len(),
            "{} chars: {text}",
            text.chars().count()
        );
    }
}

/// A `vmm` payload over the door's limit (a debug build with its debug
/// info) names its size, the limit and the remedy, as an adapter fault; the
/// door's own `payload-size` token names the limit and the remedy.
#[test]
fn an_adapter_over_the_payload_limit_names_its_size_and_remedy() {
    let max = iii_door::payload::PAYLOAD_MAX;
    assert_eq!(payload_too_large(max), None);
    assert_eq!(
        payload_too_large(max + 1),
        Some(DoorUnready::PayloadTooLarge(257))
    );
    assert_eq!(
        payload_too_large(485_610_880),
        Some(DoorUnready::PayloadTooLarge(464))
    );
    for (why, needs) in [
        (
            DoorUnready::PayloadTooLarge(464),
            &["464 MiB", "256 MiB"][..],
        ),
        (
            DoorUnready::from_check_token("payload-size"),
            &["256 MiB"][..],
        ),
    ] {
        let text = why.text("/opt/iii", true);
        for need in needs.iter().chain(&["strip --strip-debug", "--release"]) {
            assert!(text.contains(need), "{need}: {text}");
        }
        assert!(!text.contains("iii-door install"), "{text}");
        assert!(why.is_adapter_fault(), "{why:?}");
        // A release adapter is stripped and signed: a new copy, not a strip.
        let release = why.text("/opt/iii", false);
        assert!(release.ends_with(": reinstall the adapter"), "{release}");
        assert!(!release.contains("strip"), "{release}");
    }
}

#[test]
fn a_long_folder_is_replaced_by_its_placeholder() {
    let long = PathBuf::from(format!("/{}", "a".repeat(250)));
    for reason in every_reason() {
        let line = reason.reason(&long);
        assert!(line.chars().count() <= REASON_MAX, "{line}");
        let with_prefix = reason.reason_within(&long, REASON_MAX - "jail: ".len());
        assert!(
            with_prefix.chars().count() <= REASON_MAX - 6,
            "{with_prefix}"
        );
        if line.contains("sudo") {
            assert!(
                line.contains("sudo <adapter folder>/iii-door install"),
                "{line}"
            );
        }
    }
    let short = Path::new("/opt/a");
    assert!(
        DoorUnready::Absent
            .reason(short)
            .contains("sudo /opt/a/iii-door install")
    );
}

fn ready() -> DoorReadiness {
    DoorReadiness::NotNeeded
}

#[test]
fn a_cached_readiness_expires_after_its_ttl() {
    let start = Instant::now();
    let mut cache = Cache::new();
    assert!(cache.get(Role::Vmm, start).is_none());
    cache.put(Role::Vmm, start, ready());
    cache.put(
        Role::Jail,
        start,
        DoorReadiness::Unready(DoorUnready::Absent),
    );
    // Ready (and NotNeeded) for READY_TTL, a refusal for UNREADY_TTL.
    let soon = start + Duration::from_secs(9);
    assert!(cache.get(Role::Vmm, soon).is_some());
    assert!(matches!(
        cache.get(Role::Jail, soon),
        Some(DoorReadiness::Unready(DoorUnready::Absent))
    ));
    let later = start + UNREADY_TTL;
    assert!(cache.get(Role::Vmm, later).is_some());
    assert!(cache.get(Role::Jail, later).is_none());
    assert!(cache.get(Role::Vmm, start + READY_TTL).is_none());
    assert_eq!(READY_TTL, Duration::from_secs(60));
}

/// After a refusal at start the next readiness checks again.
#[test]
fn a_refusal_drops_the_cache() {
    let now = Instant::now();
    let mut cache = Cache::new();
    cache.put(Role::Vmm, now, ready());
    cache.put(Role::Jail, now, ready());
    cache.clear();
    assert!(cache.get(Role::Vmm, now).is_none());
    assert!(cache.get(Role::Jail, now).is_none());
    // The process caches, one per role: what forget_readiness clears.
    for role in [Role::Vmm, Role::Jail] {
        CACHE[role_index(role)]
            .lock()
            .unwrap()
            .put(role, Instant::now(), ready());
    }
    forget_readiness();
    for role in [Role::Vmm, Role::Jail] {
        let cache = CACHE[role_index(role)].lock().unwrap();
        assert!(cache.get(role, Instant::now()).is_none());
    }
}

/// An upgraded adapter (its file replaced) asks for a restart and never
/// writes its siblings over the new build's.
#[test]
fn a_replaced_adapter_asks_for_a_restart() {
    assert!(replaced_on_disk(Some(Path::new(
        "/opt/iii/sandbox-libkrun (deleted)"
    ))));
    assert!(!replaced_on_disk(Some(Path::new(
        "/opt/iii/sandbox-libkrun"
    ))));
    assert!(!replaced_on_disk(None));
    let text = DoorUnready::Refused("restart").text("/opt/iii", false);
    assert_eq!(
        text,
        "the adapter's file was replaced while it runs: restart the adapter"
    );
}

/// The exec part's tokens (workers#2370) are known and have their own text.
#[test]
fn the_userns_and_dynamic_payload_refusals_name_their_cause() {
    for token in ["userns", "dynamic-payload"] {
        assert!(KNOWN_TOKENS.contains(&token), "{token}");
        assert_eq!(
            DoorUnready::from_check_token(token),
            DoorUnready::Refused(token)
        );
    }
    let text = |t| DoorUnready::Refused(t).text("/opt/iii", false);
    assert!(text("userns").contains("inside a user namespace"));
    assert!(text("dynamic-payload").contains("not static"));
    for t in ["userns", "dynamic-payload"] {
        assert!(text(t).chars().count() <= REASON_MAX);
    }
}

/// A failure on the adapter's side never reads as the door's refusal.
#[test]
fn an_adapter_side_failure_does_not_blame_the_door() {
    for token in [
        "image",
        "sig-memfd",
        "spawn",
        "timeout",
        "signal",
        "restart",
    ] {
        assert!(KNOWN_TOKENS.contains(&token), "{token}");
        let text = DoorUnready::Refused(token).text("/opt/iii", false);
        assert!(!text.contains("door refused"), "{text}");
    }
    assert_eq!(
        DoorUnready::Refused("ids").text("/opt/iii", false),
        "the installed door refused: ids"
    );
}

/// A release adapter tries its signature file only: no self-sign, no pin.
#[test]
fn a_release_build_tries_only_the_signature_file() {
    assert_eq!(sources(false), [SignatureSource::File]);
    assert_eq!(
        sources(true),
        [
            SignatureSource::File,
            SignatureSource::DevSigned,
            SignatureSource::None
        ]
    );
    assert_eq!(sources(DEV_SIGN).len() > 1, DEV_SIGN);
}

#[test]
fn the_reason_of_refused_candidates() {
    use DoorUnready::*;
    use SignatureSource as S;
    let tried = |list: &[(S, &str)]| -> Vec<(S, String)> {
        list.iter().map(|(s, t)| (*s, t.to_string())).collect()
    };
    // Release: no file, a bad file, a key the door does not trust, an old epoch.
    assert_eq!(conclude(false, &[]), SignatureMissing);
    assert_eq!(
        conclude(false, &tried(&[(S::File, "bad-signature")])),
        SignatureMissing
    );
    assert_eq!(
        conclude(false, &tried(&[(S::File, "sig-format")])),
        SignatureMissing
    );
    assert_eq!(
        conclude(false, &tried(&[(S::File, "unknown-key")])),
        KeyNotTrusted
    );
    assert_eq!(
        conclude(false, &tried(&[(S::File, "epoch")])),
        AdapterRevoked
    );
    // Dev: pins first, then the dev signature, else trust a dev key.
    assert_eq!(
        conclude(
            true,
            &tried(&[(S::DevSigned, "unknown-key"), (S::None, "pin-mismatch")])
        ),
        PinnedBuildDiffers
    );
    assert_eq!(
        conclude(
            true,
            &tried(&[(S::File, "bad-signature"), (S::None, "no-signature")])
        ),
        KeyNotTrusted
    );
    assert_eq!(
        conclude(
            true,
            &tried(&[(S::DevSigned, "epoch"), (S::None, "no-signature")])
        ),
        AdapterRevoked
    );
    assert_eq!(
        conclude(
            true,
            &tried(&[
                (S::File, "epoch"),
                (S::DevSigned, "unknown-key"),
                (S::None, "no-signature")
            ])
        ),
        KeyNotTrusted
    );
}

#[test]
fn a_door_too_old_is_refused() {
    let good = AbiLine {
        abi: iii_door::DOOR_ABI,
        rev: MIN_DOOR_REV,
        epoch_min: iii_door::EPOCH_MIN,
        keys: Vec::new(),
    };
    assert!(abi_ok(&good));
    assert!(abi_ok(&AbiLine {
        rev: MIN_DOOR_REV + 1,
        epoch_min: iii_door::EPOCH_MIN + 1,
        ..good.clone()
    }));
    assert!(!abi_ok(&AbiLine {
        abi: 2,
        ..good.clone()
    }));
    assert!(!abi_ok(&AbiLine {
        rev: MIN_DOOR_REV - 1,
        ..good.clone()
    }));
    assert!(!abi_ok(&AbiLine {
        epoch_min: iii_door::EPOCH_MIN - 1,
        ..good
    }));
}

/// `adapter::info` path: a test readiness gives the per-boundary line.
#[test]
fn an_unready_door_is_a_reason_line() {
    set_test_readiness(
        Role::Jail,
        Some(DoorReadiness::Unready(DoorUnready::Absent)),
    );
    set_test_readiness(Role::Vmm, Some(DoorReadiness::NotNeeded));
    let line = unavailable(Role::Jail, REASON_MAX - "jail: ".len()).unwrap();
    assert!(line.starts_with("root step needed: sudo "), "{line}");
    assert!(line.contains("/iii-door install"), "{line}");
    assert_eq!(unavailable(Role::Vmm, REASON_MAX), None);
    set_test_readiness(Role::Jail, None);
    set_test_readiness(Role::Vmm, None);
}

#[test]
fn a_sealed_memfd_holds_the_bytes_read_only() {
    let fd = sealed_memfd(c"iii-test", true, |f| f.write_all(b"payload bytes")).unwrap();
    // SAFETY: scalar fcntl calls on a live descriptor.
    let (seals, mode) = unsafe {
        (
            libc::fcntl(fd.as_raw_fd(), libc::F_GET_SEALS),
            libc::fcntl(fd.as_raw_fd(), libc::F_GETFL) & libc::O_ACCMODE,
        )
    };
    let required = iii_door::payload::REQUIRED_SEALS;
    assert_eq!(seals & required, required);
    assert_eq!(mode, libc::O_RDONLY);
    // SAFETY: as above.
    assert!(unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFD) } & libc::FD_CLOEXEC != 0);
    use sha2::Digest as _;
    let want: [u8; 32] = sha2::Sha256::digest(b"payload bytes").into();
    assert_eq!(hash_fd(fd.as_fd()).unwrap(), want);
    let mut file = File::from(fd);
    assert!(file.write_all(b"x").is_err());
}

#[test]
fn a_signature_memfd_holds_the_file_text() {
    let sig = SignatureFile::parse(&vector("payload.iii-sig")).unwrap();
    let fd = signature_memfd(&sig).unwrap();
    // Data, never executable (MFD_NOEXEC_SEAL, Linux 6.3 and later).
    // SAFETY: scalar fcntl on a live descriptor.
    let seals = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GET_SEALS) };
    if seals & libc::F_SEAL_EXEC != 0 {
        assert_eq!(fstat(fd.as_fd()).unwrap().st_mode & 0o111, 0);
    }
    let mut text = Vec::new();
    File::from(fd).read_to_end(&mut text).unwrap();
    assert_eq!(text, vector("payload.iii-sig"));
}

#[test]
fn only_a_regular_bounded_signature_file_is_read() {
    let dir = tempfile::tempdir().unwrap();
    let good = dir.path().join("iii-jail.iii-sig");
    std::fs::write(&good, vector("payload.iii-sig")).unwrap();
    assert_eq!(read_signature(&good).unwrap().role, Role::Jail);
    let link = dir.path().join("link.iii-sig");
    std::os::unix::fs::symlink(&good, &link).unwrap();
    assert!(read_signature(&link).is_none());
    let big = dir.path().join("big.iii-sig");
    std::fs::write(&big, vec![b'a'; SIG_FILE_MAX + 1]).unwrap();
    assert!(read_signature(&big).is_none());
    let bad = dir.path().join("bad.iii-sig");
    std::fs::write(&bad, b"iii-sig v1\n").unwrap();
    assert!(read_signature(&bad).is_none());
    assert!(read_signature(&dir.path().join("absent")).is_none());
}

/// Every door child starts with no_new_privs and only its kept
/// descriptors (design section 12, Readiness: the check's state is the
/// start's).
#[test]
fn a_door_child_keeps_only_its_descriptors() {
    let kept = sealed_memfd(c"kept", false, |f| f.write_all(b"k")).unwrap();
    let other = sealed_memfd(c"other", false, |f| f.write_all(b"o")).unwrap();
    // Not close-on-exec in the parent: the child's sweep must close it.
    // SAFETY: scalar fcntl on a live descriptor.
    unsafe { libc::fcntl(other.as_raw_fd(), libc::F_SETFD, 0) };
    let (k, o) = (kept.as_raw_fd(), other.as_raw_fd());
    let mut cmd = Command::new("/bin/sh");
    cmd.arg("-c")
        .arg(format!(
            "grep '^NoNewPrivs:' /proc/self/status; \
             test -e /proc/self/fd/{k} && echo kept; \
             test -e /proc/self/fd/{o} || echo swept"
        ))
        .env_clear()
        .stdout(Stdio::piped());
    let keep = vec![k];
    // SAFETY: door_pre_exec is async-signal-safe.
    unsafe { cmd.pre_exec(move || door_pre_exec(&keep)) };
    let out = cmd.output().unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("NoNewPrivs:\t1"), "{text}");
    assert!(text.contains("kept"), "{text}");
    assert!(text.contains("swept"), "{text}");
}

/// The check runs the pinned door by descriptor and reads its refusal.
#[test]
fn a_check_runs_the_pinned_program() {
    let pin = |path: &str| InstalledDoor {
        fd: std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_PATH)
            .open(path)
            .unwrap()
            .into(),
        abi: AbiLine::parse("iii-door 1 rev 1 epoch-min 1 keys -\n").unwrap(),
    };
    let image: &'static OwnedFd = Box::leak(Box::new(
        sealed_memfd(c"p", false, |f| f.write_all(b"p")).unwrap(),
    ));
    let payload = image.as_fd();
    let Some(t) = ["/usr/bin/true", "/bin/true"]
        .into_iter()
        .find(|p| Path::new(p).exists())
    else {
        return;
    };
    assert_eq!(run_check(&pin(t), Role::Jail, payload, None), Ok(()));
    if let Some(f) = ["/usr/bin/false", "/bin/false"]
        .into_iter()
        .find(|p| Path::new(p).exists())
    {
        assert_eq!(
            run_check(&pin(f), Role::Jail, payload, None),
            Err("unknown".to_string())
        );
    }
}

#[test]
fn a_sibling_is_written_once_and_replaced_when_it_differs() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("iii-door");
    write_if_different(&path, b"one").unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"one");
    let mode = || std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(), 0o755);
    let before = std::fs::metadata(&path).unwrap().modified().unwrap();
    write_if_different(&path, b"one").unwrap();
    assert_eq!(
        std::fs::metadata(&path).unwrap().modified().unwrap(),
        before
    );
    write_if_different(&path, b"two").unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"two");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    write_if_different(&path, b"two").unwrap();
    assert_eq!(mode(), 0o755);
}

/// An inherited, sealed memfd is adopted; anything else is refused.
#[test]
fn only_an_inherited_sealed_image_is_adopted() {
    let check = |fd: &OwnedFd| {
        // SAFETY: integer-only queries, as adopt_vmm_image makes them.
        let (flags, seals) = unsafe {
            (
                libc::fcntl(fd.as_raw_fd(), libc::F_GETFD),
                libc::fcntl(fd.as_raw_fd(), libc::F_GET_SEALS),
            )
        };
        (flags, seals)
    };
    let sealed = sealed_memfd(c"img", true, |f| f.write_all(b"img")).unwrap();
    // Close-on-exec: not an inherited descriptor.
    assert_ne!(check(&sealed).0, 0);
    // An unsealed memfd.
    // SAFETY: a valid name and flags.
    let raw = unsafe { libc::memfd_create(c"open".as_ptr(), libc::MFD_ALLOW_SEALING) };
    assert!(raw >= 0);
    // SAFETY: a new descriptor.
    let open = unsafe { OwnedFd::from_raw_fd(raw) };
    assert_eq!(check(&open).0, 0);
    assert_eq!(check(&open).1 & iii_door::payload::REQUIRED_SEALS, 0);
}

#[cfg(door_dev_sign)]
mod dev {
    use super::*;

    fn key_copy(dir: &Path, mode: u32) -> PathBuf {
        let path = dir.join("dev-key");
        std::fs::write(&path, vector("test-only-key")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
        path
    }

    /// A dev build signs with a dev key: the same bytes as the openssl
    /// vector (pure Ed25519 is deterministic).
    #[test]
    fn a_dev_build_self_signs_with_a_test_key() {
        let dir = tempfile::tempdir().unwrap();
        let key = key_copy(dir.path(), 0o600);
        use sha2::Digest as _;
        let sha: [u8; 32] = sha2::Sha256::digest(vector("payload")).into();
        let signed = sign_with_key_at(&key, Role::Jail, &sha).unwrap();
        assert_eq!(signed.role, Role::Jail);
        assert_eq!(signed.epoch, iii_door::EPOCH_MIN);
        assert_eq!(Some(signed.arch), Arch::native());
        if cfg!(target_arch = "x86_64") && iii_door::EPOCH_MIN == 1 {
            assert_eq!(signed.to_text().as_bytes(), vector("payload.iii-sig"));
        }
    }

    #[test]
    fn a_dev_key_is_read_only_when_private_and_exact() {
        let dir = tempfile::tempdir().unwrap();
        let key = key_copy(dir.path(), 0o600);
        assert!(read_dev_key(&key).is_some());
        std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o640)).unwrap();
        assert!(read_dev_key(&key).is_none());
        std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).unwrap();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&key, &link).unwrap();
        assert!(read_dev_key(&link).is_none());
        let long = dir.path().join("long");
        std::fs::write(&long, [vector("test-only-key"), b"\n".to_vec()].concat()).unwrap();
        std::fs::set_permissions(&long, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(read_dev_key(&long).is_none());
        assert!(read_dev_key(&dir.path().join("absent")).is_none());
    }
}

#[cfg(not(door_dev_sign))]
#[test]
fn a_release_build_has_no_self_sign() {
    const { assert!(!DEV_SIGN) };
    assert_eq!(dev_key_env(), None);
    // Not even with the variable set: a release never passes a dev key.
    assert_eq!(dev_key_env_from(|_| Some("/k".into())), None);
}

/// A dev build passes the daemon's `III_DEV_SIGNING_KEY` on, and nothing
/// when it is unset.
#[cfg(door_dev_sign)]
#[test]
fn a_dev_build_passes_its_signing_key_on() {
    let key = iii_door::devkey::DEV_KEY_ENV;
    let got = dev_key_env_from(|name| (name == key).then(|| "/home/u/key".into()));
    assert_eq!(got, Some((key, "/home/u/key".into())));
    assert_eq!(dev_key_env_from(|_| None), None);
}

/// Every token the door prints is in the table, so none falls to `unknown`.
#[test]
fn every_door_token_is_known() {
    use iii_door::DoorError as E;
    // A new door error fails to compile here until both lists name it.
    let listed = |e: &E| match e {
        E::Usage
        | E::StatusUnreadable
        | E::Seccomp
        | E::Root
        | E::Ids
        | E::Caps
        | E::NoNewPrivs
        | E::Threads
        | E::Traced
        | E::Dumpable
        | E::UnsupportedArch
        | E::Role
        | E::Mode
        | E::VmmArgs
        | E::VmmEnv
        | E::Fds
        | E::UserNamespace
        | E::TrustFile
        | E::NotSealedMemfd
        | E::PayloadSize
        | E::PayloadNotExecutable
        | E::MemfdNoexec
        | E::NotNativeElf
        | E::PayloadRead
        | E::PayloadCopy
        | E::DynamicPayload
        | E::SignatureRead
        | E::SignatureFormat
        | E::SignatureRole
        | E::SignatureArch
        | E::Epoch
        | E::UnknownKey
        | E::BadSignature
        | E::NoSignature
        | E::PinMismatch
        | E::Exec(_)
        | E::InstallNotRoot
        | E::InstallNoSudoUser
        | E::InstallInput(_)
        | E::InstallIo(_)
        | E::InstallAppArmor(_) => (),
    };
    for error in [
        E::Usage,
        E::StatusUnreadable,
        E::Seccomp,
        E::Root,
        E::Ids,
        E::Caps,
        E::NoNewPrivs,
        E::Threads,
        E::Traced,
        E::Dumpable,
        E::UnsupportedArch,
        E::Role,
        E::Mode,
        E::VmmArgs,
        E::VmmEnv,
        E::Fds,
        E::UserNamespace,
        E::TrustFile,
        E::NotSealedMemfd,
        E::PayloadSize,
        E::PayloadNotExecutable,
        E::MemfdNoexec,
        E::NotNativeElf,
        E::PayloadRead,
        E::PayloadCopy,
        E::DynamicPayload,
        E::SignatureRead,
        E::SignatureFormat,
        E::SignatureRole,
        E::SignatureArch,
        E::Epoch,
        E::UnknownKey,
        E::BadSignature,
        E::NoSignature,
        E::PinMismatch,
        E::Exec(1),
        E::InstallNotRoot,
        E::InstallNoSudoUser,
        E::InstallInput(String::new()),
        E::InstallIo(String::new()),
        E::InstallAppArmor(String::new()),
    ] {
        listed(&error);
        assert!(KNOWN_TOKENS.contains(&error.token()), "{error:?}");
        // The door's own line parses back to its token.
        assert_eq!(
            token_of(format!("{error}\n").as_bytes()),
            Some(error.token())
        );
    }
}
