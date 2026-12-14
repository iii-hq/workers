use super::*;
use iii_supervisor::sealed_gate::HostGate;
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex};

const ID: &str = "00000000000040008000000000000001";

#[test]
fn only_absence_of_both_trusted_inputs_selects_ordinary_boot() {
    let p = PathBuf::from("/dev/mock");
    assert_eq!(route(None, None, |_, _| panic!(), || Ok(42)).unwrap(), 42);
    for (id, port) in [(Some(ID.into()), None), (None, Some(p.clone()))] {
        assert!(route::<()>(id, port, |_, _| panic!(), || panic!()).is_err());
    }
    assert!(
        route::<()>(
            Some(ID.into()),
            Some(p),
            |_, _| Err(refused("installer refused")),
            || panic!()
        )
        .is_err()
    );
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
            |slot| enter(if slot.file { "file" } else { "directory" }),
            || {
                enter("workspace").map_err(InitError::Sealed)?;
                enter("resources").map_err(InitError::Sealed)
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
        Err(_) => assert!(fail_at.is_some()),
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
