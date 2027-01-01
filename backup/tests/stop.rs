//! Stopping is process-wide, so this test has a binary of its own.
use backup::{Host, keys::Credentials, restic::Repository};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    time::{Duration, Instant},
};

#[test]
fn stopping_ends_restic_and_removes_the_restored_copy() {
    let dir = tempfile::tempdir().unwrap();
    let stub = dir.path().join("restic");
    let started = dir.path().join("started");
    fs::write(
        &stub,
        format!(
            "#!/bin/sh\necho $$ > '{}'\nexec sleep 60\n",
            started.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&stub, fs::Permissions::from_mode(0o700)).unwrap();
    let host = Host {
        project: dir.path().join("project"),
        home: dir.path().join("backup"),
        restic: stub,
        extra: Default::default(),
        approved: vec![],
        prepare: None,
        omit_buckets: vec![],
        omit_stores: vec![],
    };
    host.initialize().unwrap();
    let begin = Instant::now();
    std::thread::scope(|scope| {
        let job = scope.spawn(|| {
            let auth = Credentials {
                password: "fixture".into(),
                aws: None,
            };
            Repository {
                host: &host,
                location: "local".into(),
                auth: &auth,
            }
            .rehearse(&"a".repeat(64))
        });
        while !fs::read_to_string(&started).is_ok_and(|pid| pid.ends_with('\n')) {
            assert!(begin.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(fs::read_dir(&host.home).unwrap().next().is_some());
        backup::stop();
        assert!(job.join().unwrap().is_err());
    });
    assert!(begin.elapsed() < Duration::from_secs(30));
    let pid: i32 = fs::read_to_string(&started)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    // SAFETY: signal 0 only checks whether the process exists.
    assert_ne!(unsafe { libc::kill(pid, 0) }, 0);
    assert!(fs::read_dir(&host.home).unwrap().next().is_none());
}
