use super::*;
use iii_supervisor::sealed_gate::HostGate;
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex};

const ID: &str = "00000000000040008000000000000001";

#[test]
fn framed_argv_preserves_program_and_literals() {
    use iii_supervisor::{env_channel, sealed_gate::encode_argv};
    for words in [
        vec!["/worker"],
        vec!["/program with space", "", "a b", "$(id); * ' \"\n"],
        vec!["/bin/sh", "-c", "echo hi"],
    ] {
        let argv: Vec<_> = words.iter().map(|s| s.to_string()).collect();
        let pairs = vec![
            (ARGV_ENV.into(), encode_argv(&argv).unwrap()),
            ("III_WORKER_WORKDIR".into(), "/wrong".into()),
            ("VISIBLE".into(), "ok".into()),
        ];
        let frame = env_channel::encode_frame(&pairs).unwrap();
        let cmd = framed_command(
            env_channel::read_frame(&mut frame.as_slice()).unwrap(),
            "/workspace".as_ref(),
        )
        .unwrap();
        assert_eq!(cmd.get_program(), words[0]);
        assert!(
            cmd.get_args()
                .eq(words[1..].iter().map(std::ffi::OsStr::new))
        );
        assert_eq!(cmd.get_current_dir(), Some(Path::new("/workspace")));
        assert!(cmd.get_envs().all(|(k, _)| !reserved(k.to_str().unwrap())));
        assert!(
            cmd.get_envs()
                .any(|(k, v)| k == "VISIBLE" && v == Some("ok".as_ref()))
        );
    }
}

#[test]
fn framed_argv_rejects_missing_ambiguous_or_invalid_data() {
    let build = |pairs| framed_command(pairs, "/".as_ref());
    let field = || (ARGV_ENV.to_owned(), r#"["/worker"]"#.to_owned());
    assert!(build(vec![]).is_err());
    for key in [ARGV_ENV, BOOT_ID_ENV, ENV_PORT_ENV, "III_WORKER_CMD"] {
        assert!(build(vec![field(), (key.into(), field().1)]).is_err());
    }
    for bad in [
        "[",
        "{}",
        "[]",
        r#"[""]"#,
        r#"["relative"]"#,
        r#"["/bin","a\u0000b"]"#,
        &" ".repeat(65537),
    ] {
        assert!(build(vec![(ARGV_ENV.into(), bad.into())]).is_err());
    }
}

#[test]
fn entry_selects_route_before_port_discovery() {
    let private = Some("/init.sealed.krun".as_ref());
    let ordinary = Some("/init.krun".as_ref());
    for id in [None, Some("".as_ref())] {
        assert!(
            route::<()>(
                private,
                id,
                |_| panic!("port lookup"),
                || panic!("ordinary")
            )
            .is_err()
        );
    }
    assert!(
        route::<()>(
            private,
            Some(ID.as_ref()),
            |_| Err(refused("port unavailable")),
            || panic!()
        )
        .is_err()
    );
    assert!(route(private, Some(ID.as_ref()), |id| Ok(id == ID), || panic!()).unwrap());
    for id in [None, Some(ID.as_ref())] {
        assert!(route(ordinary, id, |_| panic!("port lookup"), || Ok(true)).unwrap());
    }
    assert!(route::<()>(None, None, |_| panic!(), || panic!()).is_err());
}

#[test]
fn worker_keys_cannot_choose_ports_limits_workdir_or_mode() {
    for k in [
        BOOT_ID_ENV,
        "III_SEALED_PORT",
        ENV_PORT_ENV,
        "III_SHELL_PORT",
        "III_SOURCE_SYNC_READY",
        "III_BLOCK_ROOT_UPPER",
        "III_WORKER_MEM_BYTES",
        "III_INIT_NOFILE",
        "III_WORKER_WORKDIR",
        "III_VIRTIOFS_MOUNTS",
        "III_BUILD_EXPORT",
    ] {
        assert!(reserved(k), "{k}");
    }
    assert!(!reserved("III_ENGINE_URL"));
}

// Inert callbacks; the only real I/O is the private in-process socket pair.
fn exercise(fail_at: Option<&'static str>, release: bool) -> Vec<&'static str> {
    let slots = [("directory", false), ("file", true)].map(|(tag, file)| MountSpec {
        tag: tag.into(),
        guest_path: format!("/data/{tag}"),
        file,
        read_only: file,
        entry: None,
    });
    let (host, guest) = UnixStream::pair().unwrap();
    for end in [&host, &guest] {
        end.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        end.set_write_timeout(Some(Duration::from_secs(2))).unwrap();
    }
    let events = Arc::new(Mutex::new(vec![]));
    let recorded = events.clone();
    let worker = std::thread::spawn(move || {
        let enter = |step| {
            recorded.lock().unwrap().push(step);
            if fail_at == Some(step) {
                Err(io::Error::other("injected refusal"))
            } else {
                Ok(())
            }
        };
        install_and_wait(
            guest,
            ID,
            |slots: &[MountSpec]| {
                slots
                    .iter()
                    .try_for_each(|slot| enter(if slot.file { "file" } else { "directory" }))
            },
            || {
                enter("workspace")
                    .map_err(|e| (InstallRefusal::Workspace, InitError::Sealed(e)))?;
                enter("resources").map_err(|e| (InstallRefusal::Resources, InitError::Sealed(e)))
            },
        )?;
        enter("dispatch").map_err(InitError::Sealed)
    });
    match HostGate::install(host, ID, &slots) {
        Ok(mut gate) => {
            assert!(fail_at.is_none());
            assert_eq!(
                *events.lock().unwrap(),
                ["directory", "file", "workspace", "resources"]
            );
            if release {
                gate.release().unwrap();
            }
        }
        Err(e) => {
            let expected = match fail_at {
                Some("workspace") => InstallRefusal::Workspace,
                Some("resources") => InstallRefusal::Resources,
                Some("file" | "directory") => InstallRefusal::Mount,
                other => panic!("unexpected {other:?}"),
            };
            assert_eq!(
                e.get_ref().and_then(|e| e.downcast_ref::<InstallRefusal>()),
                Some(&expected)
            );
        }
    }
    assert_eq!(worker.join().unwrap().is_ok(), fail_at.is_none() && release);
    Arc::try_unwrap(events).unwrap().into_inner().unwrap()
}

#[test]
fn dispatch_follows_each_slot_limits_and_exact_release() {
    assert_eq!(
        exercise(None, true),
        ["directory", "file", "workspace", "resources", "dispatch"]
    );
    assert_eq!(
        exercise(None, false),
        ["directory", "file", "workspace", "resources"]
    );
}

#[test]
fn each_slot_and_resource_error_withholds_the_receipt() {
    assert_eq!(exercise(Some("directory"), true), ["directory"]);
    assert_eq!(exercise(Some("file"), true), ["directory", "file"]);
    assert_eq!(
        exercise(Some("workspace"), true),
        ["directory", "file", "workspace"]
    );
    assert_eq!(
        exercise(Some("resources"), true),
        ["directory", "file", "workspace", "resources"]
    );
}

#[test]
fn virtio_zero_is_transient_only_before_the_first_plan_byte() {
    struct Script<'a>(std::collections::VecDeque<&'a [u8]>);
    impl Read for Script<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let Some(chunk) = self.0.front_mut() else {
                return Ok(0);
            };
            let n = chunk.read(buf)?;
            if chunk.is_empty() {
                self.0.pop_front();
            }
            Ok(n)
        }
    }
    impl Write for Script<'_> {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            panic!("read-only test")
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let plan = format!(r#"["iii.seal/2","{ID}",[]]"#);
    let header = (plan.len() as u32).to_be_bytes();
    let stream = |chunks, duration| Deadline {
        file: Script(chunks),
        until: Instant::now() + duration,
        received: false,
    };
    let case = |chunks| stream(chunks, Duration::from_secs(2));
    let good = case([&[][..], &header, plan.as_bytes()].into());
    assert!(GuestGate::receive(good, ID).unwrap().mounts().is_empty());
    let cut = case([&header[..1], &[], &header[1..], plan.as_bytes()].into());
    assert_eq!(
        GuestGate::receive(cut, ID).err().unwrap().kind(),
        io::ErrorKind::UnexpectedEof
    );
    let mut none = stream(Default::default(), Duration::from_millis(15));
    assert_eq!(
        none.read(&mut [0]).unwrap_err().kind(),
        io::ErrorKind::TimedOut
    );
}
