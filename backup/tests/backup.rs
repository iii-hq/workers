//! The ignored tests need `TEST_RESTIC`, the absolute path of restic. CI runs
//! them with `cargo test -- --ignored`.
use backup::{
    Host, Settings, Status,
    keys::{self, Credentials},
    restic::Repository,
    snapshot,
};
use rusqlite::Connection;
use std::{collections::BTreeMap, env, fs, time::Instant};
use tempfile::TempDir;

fn real_restic() {
    assert!(
        env::var_os("TEST_RESTIC").is_some(),
        "set TEST_RESTIC to the path of restic"
    );
}

fn fixture() -> (TempDir, Host) {
    let dir = tempfile::tempdir().unwrap();
    let host = Host {
        project: dir.path().join("project"),
        home: dir.path().join("backup"),
        restic: env::var_os("TEST_RESTIC")
            .unwrap_or_else(|| "restic".into())
            .into(),
        extra: BTreeMap::new(),
        approved: vec![],
        prepare: None,
        omit_buckets: vec!["media".into()],
        omit_stores: vec![],
    };
    host.initialize().unwrap();
    fs::create_dir_all(host.project.join("data")).unwrap();
    fs::write(host.project.join("worker-compose.yaml"), "containers: {}").unwrap();
    (dir, host)
}

#[test]
fn settings_are_bounded_and_cannot_select_an_arbitrary_repository() {
    let (_dir, host) = fixture();
    assert!(
        host.repository(&Settings::default())
            .unwrap()
            .ends_with("repository")
    );
    for settings in [
        Settings {
            keep_days: 0,
            ..Settings::default()
        },
        Settings {
            daily_at: "25:61".into(),
            ..Settings::default()
        },
        Settings {
            destination: "sftp:someone:/path".into(),
            ..Settings::default()
        },
    ] {
        assert!(host.repository(&settings).is_err());
    }
}

#[test]
fn escrow_needs_both_items_and_the_original_vault() {
    let data = [7; 32];
    let item = keys::wrap("synthetic", "test", &data).unwrap();
    assert_eq!(keys::unwrap("synthetic", "test", &item).unwrap(), data);
    assert!(keys::unwrap("different", "test", &item).is_err());
    assert!(keys::unwrap("synthetic", "another", &item).is_err());
}

#[test]
fn online_backup_has_committed_wal_pages_and_no_raw_key_copies() {
    let (_dir, host) = fixture();
    let db = Connection::open(host.project.join("data/live.db")).unwrap();
    db.execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE t(n); INSERT INTO t VALUES (7); BEGIN; INSERT INTO t VALUES (8)").unwrap();
    for f in [
        "old/master.key",
        "storage/buckets/files/objects/aa",
        "storage/buckets/files/thumbnails/cc",
        "storage/buckets/media/objects/bb",
        "storage/thumbnails/of-media.thumb",
    ] {
        let p = host.project.join("data").join(f);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, "test").unwrap();
    }
    snapshot::stage(&host).unwrap();
    let data = host.home.join("staged/project/data");
    let copy = Connection::open(data.join("live.db")).unwrap();
    assert_eq!(
        copy.query_row("select sum(n) from t", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        7
    );
    assert!(!data.join("live.db-wal").exists());
    assert!(!data.join("old/master.key").exists());
    assert!(data.join("storage/buckets/files/objects/aa").exists());
    assert!(data.join("storage/buckets/files/thumbnails/cc").exists());
    assert!(!data.join("storage/buckets/media").exists());
    // `storage` makes them again, and they show what an omitted bucket holds.
    assert!(!data.join("storage/thumbnails").exists());
}

#[test]
fn checkpoint_requires_arming_and_refreshes_both_stores() {
    let (_dir, host) = fixture();
    snapshot::stage(&host).unwrap();
    snapshot::checkpoint(&host).unwrap();
    assert!(!host.home.join("staged/checkpoint.json").exists());
    for name in ["state", "queue", "secrets"] {
        let path = host.project.join("data").join(name);
        fs::create_dir_all(&path).unwrap();
        for n in 0..3 {
            fs::write(path.join(n.to_string()), name).unwrap();
        }
    }
    let id = "a".repeat(64);
    backup::save(
        &host.home.join("status.json"),
        &Status {
            snapshot: id.clone(),
            ..Status::default()
        },
    )
    .unwrap();
    backup::save(&host.home.join("armed"), &(id, backup::now())).unwrap();
    snapshot::checkpoint(&host).unwrap();
    for name in ["queue", "state", "secrets"] {
        assert!(
            host.home
                .join("staged/project/data")
                .join(name)
                .join("0")
                .exists()
        );
    }
    assert!(!host.home.join("armed").exists());
}

#[test]
fn only_links_whose_target_is_in_the_snapshot_are_kept() {
    use std::os::unix::fs::symlink;
    let (dir, host) = fixture();
    let data = host.project.join("data");
    let _socket = std::os::unix::net::UnixListener::bind(data.join("s")).unwrap();
    fs::write(data.join("file"), "kept").unwrap();
    symlink("file", data.join("inside")).unwrap();
    snapshot::stage(&host).unwrap();
    let staged = host.home.join("staged");
    let copy = staged.join("project/data");
    assert_eq!(
        fs::read_link(copy.join("inside")).unwrap().to_str(),
        Some("file")
    );
    assert!(!copy.join("s").exists());
    snapshot::validate(&staged).unwrap();
    fs::create_dir(data.join("state")).unwrap();
    fs::write(data.join("state/current"), "live").unwrap();
    fs::write(dir.path().join("outside"), "test").unwrap();
    for target in [
        dir.path().join("outside"),
        "../../outside".into(),
        "missing".into(),
        // Its restored copy would point at this project.
        data.join("file"),
        // Online copies leave it out.
        "state/current".into(),
    ] {
        symlink(&target, data.join("link")).unwrap();
        assert!(snapshot::stage(&host).is_err(), "{target:?}");
        fs::remove_file(data.join("link")).unwrap();
    }
    symlink("missing", host.project.join("skills")).unwrap();
    assert!(snapshot::stage(&host).is_err());
    fs::remove_file(host.project.join("skills")).unwrap();
    snapshot::stage(&host).unwrap();
    fs::remove_file(copy.join("file")).unwrap();
    assert!(snapshot::validate(&staged).is_err());
}

#[test]
fn a_locked_browser_profile_is_left_out_and_reported() {
    use std::os::unix::fs::symlink;
    let (_dir, host) = fixture();
    let profile = host.project.join("data/browser/profile");
    fs::create_dir_all(&profile).unwrap();
    fs::write(host.project.join("data/browser/tabs.json"), "[]").unwrap();
    let db = Connection::open(profile.join("History")).unwrap();
    db.execute_batch("PRAGMA locking_mode=EXCLUSIVE; CREATE TABLE t(n); INSERT INTO t VALUES (1)")
        .unwrap();
    symlink("host-1234", profile.join("SingletonLock")).unwrap();
    assert_eq!(snapshot::stage(&host).unwrap(), ["browser/profile"]);
    let copy = host.home.join("staged/project/data/browser");
    assert!(copy.join("tabs.json").exists());
    assert!(!copy.join("profile").exists());
    drop(db);

    // Only the lock keeps a profile out. The other links lead nowhere.
    fs::remove_file(profile.join("SingletonLock")).unwrap();
    symlink("123", profile.join("SingletonCookie")).unwrap();
    assert!(snapshot::stage(&host).unwrap().is_empty());
    assert!(copy.join("profile/History").exists());
    assert!(
        copy.join("profile/SingletonCookie")
            .symlink_metadata()
            .is_err()
    );
}

#[test]
fn copies_keep_permissions_and_files_that_only_look_like_sidecars() {
    use std::os::unix::fs::PermissionsExt;
    let (_dir, host) = fixture();
    let private = host.project.join("data/private");
    fs::create_dir(&private).unwrap();
    let db = private.join("hooks.db");
    Connection::open(&db)
        .unwrap()
        .execute_batch("CREATE TABLE t(n)")
        .unwrap();
    fs::write(private.join("notes"), "text").unwrap();
    fs::write(private.join("notes-journal"), "text").unwrap();
    fs::set_permissions(&db, fs::Permissions::from_mode(0o600)).unwrap();
    fs::set_permissions(&private, fs::Permissions::from_mode(0o700)).unwrap();
    snapshot::stage(&host).unwrap();
    let copy = host.home.join("staged/project/data/private");
    let mode = |path: &std::path::Path| path.metadata().unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&copy), 0o700);
    assert_eq!(mode(&copy.join("hooks.db")), 0o600);
    assert!(copy.join("notes-journal").exists());
}

#[test]
fn an_abandoned_preparation_stops_blocking_once_it_expires() {
    let (_dir, host) = fixture();
    snapshot::stage(&host).unwrap();
    let marker = host.home.join("armed");
    backup::save(&marker, &("a".repeat(64), backup::now() - 1000)).unwrap();
    assert!(snapshot::stage(&host).is_err());
    assert!(marker.exists());
    backup::save(&marker, &("a".repeat(64), backup::now() - 2000)).unwrap();
    snapshot::stage(&host).unwrap();
    assert!(!marker.exists());
}

#[test]
fn files_and_databases_may_change_while_they_are_copied() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let (_dir, host) = fixture();
    let data = host.project.join("data");
    fs::write(data.join("unused.db"), "").unwrap();
    let db = Connection::open(data.join("busy.db")).unwrap();
    db.execute_batch(
        "PRAGMA journal_mode=WAL; CREATE TABLE t(b); CREATE TABLE n(i);
         WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM c WHERE x<5000)
         INSERT INTO t SELECT randomblob(4000) FROM c;",
    )
    .unwrap();
    let stop = AtomicBool::new(false);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            while !stop.load(Ordering::Relaxed) {
                db_write(&data);
                for n in 0..20 {
                    let _ = fs::write(data.join(format!("cache-{n}")), "x");
                }
                for n in 0..20 {
                    let _ = fs::remove_file(data.join(format!("cache-{n}")));
                }
            }
        });
        let results: Vec<_> = (0..5).map(|_| snapshot::stage(&host)).collect();
        stop.store(true, Ordering::Relaxed);
        for result in results {
            result.unwrap();
        }
    });
    let copy = host.home.join("staged/project/data");
    assert!(copy.join("unused.db").exists());
    let rows: i64 = Connection::open(copy.join("busy.db"))
        .unwrap()
        .query_row("SELECT count(*) FROM t", [], |r| r.get(0))
        .unwrap();
    assert_eq!(rows, 5000);
}

fn db_write(data: &std::path::Path) {
    let db = Connection::open(data.join("busy.db")).unwrap();
    db.busy_timeout(std::time::Duration::from_secs(5)).unwrap();
    db.execute("INSERT INTO n VALUES (1)", []).unwrap();
}

#[test]
#[ignore = "needs restic in TEST_RESTIC"]
fn restic_rehearsal_is_isolated_and_rejects_a_wrong_password() {
    real_restic();
    let (_dir, host) = fixture();
    let auth = Credentials {
        password: "fixture".into(),
        aws: None,
    };
    let settings = Settings::default();
    let location = host.repository(&settings).unwrap();
    let repo = Repository {
        host: &host,
        auth: &auth,
        location: location.clone(),
    };
    let result = repo
        .run(&settings, backup::restic::Mode::Online, Status::default())
        .unwrap();
    assert!(result.bytes > 0 && result.last_verified > 0);
    let mut failed = result.clone();
    failed.failure = Some("newer attempt failed".into());
    failed.last_verified = 0;
    let checked = repo.recheck(failed).unwrap();
    assert_eq!(checked.failure.as_deref(), Some("newer attempt failed"));
    assert_eq!(checked.last_backup, result.last_backup);
    assert!(checked.last_verified > 0);
    let wrong = Credentials {
        password: "wrong".into(),
        aws: None,
    };
    let bad = Repository {
        host: &host,
        auth: &wrong,
        location,
    };
    assert!(bad.rehearse(&result.snapshot).is_err());
}

#[test]
fn online_copy_skips_live_state_and_queue_and_keeps_opaque_objects() {
    let (_dir, mut host) = fixture();
    host.omit_buckets.clear();
    for file in [
        "queue/current",
        "state/current",
        "storage/buckets/media/objects/data.key",
        "storage/buckets/files/objects/name.tmp",
    ] {
        let file = host.project.join("data").join(file);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, "kept").unwrap();
    }
    snapshot::stage(&host).unwrap();
    let copy = host.home.join("staged/project/data");
    assert!(!copy.join("state").exists() && !copy.join("queue").exists());
    assert!(
        copy.join("storage/buckets/media/objects/data.key")
            .is_file()
    );
    assert!(
        copy.join("storage/buckets/files/objects/name.tmp")
            .is_file()
    );
}

#[test]
fn an_omitted_storage_is_reported_if_it_is_there() {
    let (dir, mut host) = fixture();
    host.omit_stores = vec!["storage".into()];
    assert!(snapshot::stage(&host).unwrap().is_empty());
    // A link to another disk would fail the run if it were copied.
    let storage = host.project.join("data/storage");
    std::os::unix::fs::symlink(dir.path(), &storage).unwrap();
    assert_eq!(snapshot::stage(&host).unwrap(), ["storage"]);
    fs::remove_file(&storage).unwrap();
    fs::create_dir_all(storage.join("buckets/files")).unwrap();
    assert_eq!(snapshot::stage(&host).unwrap(), ["storage"]);
    assert!(!host.home.join("staged/project/data/storage").exists());
}

#[test]
fn the_lock_ends_with_its_guard_while_another_program_starts() {
    let (_dir, host) = fixture();
    let lock = host.lock().unwrap();
    // A program that is being started is a copy of this process for a moment,
    // with the same open files. This one stays such a copy.
    // SAFETY: the copy calls nothing but these two functions, which are safe
    // after a fork, and it is ended and reaped below.
    let copy = unsafe {
        let pid = libc::fork();
        if pid == 0 {
            libc::sleep(30);
            libc::_exit(0);
        }
        pid
    };
    assert!(copy > 0);
    drop(lock);
    let again = host.lock();
    // SAFETY: the copy is not reaped yet, so its PID is its own.
    unsafe {
        libc::kill(copy, libc::SIGKILL);
        libc::waitpid(copy, std::ptr::null_mut(), 0);
    }
    assert!(again.is_ok());
}

#[test]
fn stale_or_concurrent_checkpoint_cannot_replace_a_preparation() {
    let (_dir, mut host) = fixture();
    snapshot::stage(&host).unwrap();
    let marker = host.home.join("armed");
    let id = "a".repeat(64);
    backup::save(
        &host.home.join("status.json"),
        &Status {
            snapshot: id.clone(),
            ..Status::default()
        },
    )
    .unwrap();
    backup::save(&marker, &(&id, 0u64)).unwrap();
    assert!(snapshot::checkpoint(&host).is_err());
    backup::save(&marker, &("b".repeat(64), backup::now())).unwrap();
    assert!(snapshot::checkpoint(&host).is_err());
    backup::save(&marker, &(&id, backup::now())).unwrap();
    assert!(snapshot::stage(&host).is_err());
    let lock = host.lock().unwrap();
    assert!(snapshot::checkpoint(&host).is_err());
    drop(lock);

    // Without a store's folder the snapshot would lack it. The preparation
    // stays, so that the host can say that this is meant.
    let told = |host: &Host| {
        let error = snapshot::checkpoint(host).unwrap_err();
        let why = backup::fault::describe(&error);
        assert_eq!(why.code, "STORE_MISSING");
        why.message
    };
    assert!(told(&host).contains("data/state"));
    fs::create_dir(host.project.join("data/state")).unwrap();
    assert!(told(&host).contains("data/queue"));
    host.omit_stores = vec!["queue".into()];
    snapshot::checkpoint(&host).unwrap();
    let copy = host.home.join("staged");
    assert!(copy.join("project/data/state").is_dir());
    let record = fs::read(copy.join("checkpoint.json")).unwrap();
    let record: serde_json::Value = serde_json::from_slice(&record).unwrap();
    assert_eq!(record[3], serde_json::json!(["state"]));
    assert!(snapshot::stage(&host).is_err());
    snapshot::clear(&host).unwrap();
    snapshot::stage(&host).unwrap();
}

#[test]
#[ignore = "needs restic in TEST_RESTIC"]
fn coordinated_restore_keeps_checkpoint_and_does_not_reuse_it() {
    use backup::restic::Mode;
    real_restic();
    let (_dir, host) = fixture();
    for name in snapshot::STORES {
        fs::create_dir(host.project.join("data").join(name)).unwrap();
    }
    let auth = Credentials {
        password: "fixture".into(),
        aws: None,
    };
    let settings = Settings::default();
    let repo = Repository {
        host: &host,
        auth: &auth,
        location: host.repository(&settings).unwrap(),
    };
    let mut prepared = repo
        .run(&settings, Mode::Prepare, Status::default())
        .unwrap();
    assert!(host.home.join("armed").is_file());
    assert_eq!(prepared.checkpoint, 0);
    assert!(repo.run(&settings, Mode::Finish, prepared.clone()).is_err());
    for name in ["state", "queue"] {
        let path = host.project.join("data").join(name);
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("current"), name).unwrap();
    }
    snapshot::checkpoint(&host).unwrap();
    let elsewhere = Repository {
        host: &host,
        auth: &auth,
        location: "sftp:fake:/test".into(),
    };
    assert!(
        elsewhere
            .run(&settings, Mode::Finish, prepared.clone())
            .is_err()
    );
    // Files keep the time they were copied at, however late the finish is.
    prepared.last_backup -= 100;
    let copied = prepared.last_backup;
    let done = repo.run(&settings, Mode::Finish, prepared).unwrap();
    assert_eq!(done.last_backup, copied);
    assert_eq!(done.coordinated_snapshot, done.snapshot);
    assert!(done.checkpoint > 0);
    assert!(!host.home.join("staged").exists());
    assert!(repo.run(&settings, Mode::Finish, done.clone()).is_err());
    let online = repo.run(&settings, Mode::Online, done.clone()).unwrap();
    assert_eq!(online.coordinated_snapshot, done.snapshot);
    assert_eq!(online.checkpoint, done.checkpoint);
    repo.rehearse(&online.coordinated_snapshot).unwrap();
}

#[test]
fn a_missing_configured_export_cannot_produce_a_verified_backup() {
    let (_dir, mut host) = fixture();
    let export = host.project.join("export");
    host.extra.insert("database".into(), export.clone());
    fs::create_dir(&export).unwrap();
    fs::write(export.join("manifest"), b"verified").unwrap();
    let dump = host.project.join("dump");
    fs::write(&dump, b"one file").unwrap();
    host.extra.insert("dump".into(), dump);
    snapshot::stage(&host).unwrap();
    assert!(host.home.join("staged/extra/dump").is_file());
    let copy = host.home.join("staged/extra/database/manifest");
    assert_eq!(fs::read(&copy).unwrap(), b"verified");
    fs::remove_dir_all(&export).unwrap();
    assert!(snapshot::stage(&host).is_err());
    assert_eq!(fs::read(copy).unwrap(), b"verified");
    // An unmounted volume leaves its mount point.
    fs::create_dir(export).unwrap();
    assert!(snapshot::stage(&host).is_err());
}

#[test]
fn a_configured_source_inside_staging_is_rejected_before_cleanup() {
    let (_dir, mut host) = fixture();
    let export = host.home.join("staged/source");
    fs::create_dir_all(&export).unwrap();
    fs::write(export.join("keep"), b"keep").unwrap();
    host.extra.insert("source".into(), export.clone());
    assert!(snapshot::stage(&host).is_err());
    assert_eq!(fs::read(export.join("keep")).unwrap(), b"keep");
}

#[test]
fn leftovers_of_a_killed_run_are_swept_and_nothing_else_is() {
    let (_dir, host) = fixture();
    fs::create_dir_all(host.home.join(".tmpabc/project")).unwrap();
    fs::write(host.home.join(".tmpabc/project/plain"), "restored").unwrap();
    fs::write(host.home.join(".tmpdef"), "unsaved").unwrap();
    fs::create_dir(host.home.join("repository")).unwrap();
    fs::write(host.home.join("status.json"), "{}").unwrap();
    snapshot::sweep(&host).unwrap();
    let mut left: Vec<_> = fs::read_dir(&host.home)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    left.sort();
    assert_eq!(left, ["repository", "status.json"]);
}

#[test]
#[ignore = "needs restic in TEST_RESTIC"]
fn a_lock_left_by_a_killed_restic_does_not_block_the_next_run() {
    use std::process::{Command, Stdio};
    real_restic();
    let (_dir, host) = fixture();
    let auth = Credentials {
        password: "fixture".into(),
        aws: None,
    };
    let settings = Settings::default();
    let location = host.repository(&settings).unwrap();
    let repo = Repository {
        host: &host,
        auth: &auth,
        location: location.clone(),
    };
    let online = backup::restic::Mode::Online;
    let first = repo.run(&settings, online, Status::default()).unwrap();
    let locks = || {
        // Restic writes a lock under a longer name first, and then renames it.
        fs::read_dir(host.home.join("repository/locks"))
            .unwrap()
            .filter(|entry| entry.as_ref().unwrap().file_name().len() == 64)
            .count()
    };
    assert_eq!(locks(), 0);
    // `backup --stdin` shares its lock and waits for the open pipe. `prune` takes
    // an exclusive one, and restic waits a moment before it uses any lock.
    for command in [&["backup", "--stdin"][..], &["prune"]] {
        let kill = || {
            let mut killed = Command::new(&host.restic)
                .args(["--repo", &location])
                .args(command)
                .env("RESTIC_PASSWORD", "fixture")
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            let begin = Instant::now();
            while locks() == 0 {
                assert!(begin.elapsed().as_secs() < 30);
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            killed.kill().unwrap();
            killed.wait().unwrap();
            assert_eq!(locks(), 1);
        };
        kill();
        repo.recheck(first.clone()).unwrap();
        assert_eq!(locks(), 0);
        kill();
        repo.run(&settings, online, first.clone()).unwrap();
        assert_eq!(locks(), 0);
    }
}

#[test]
#[ignore = "needs restic in TEST_RESTIC"]
fn retention_is_one_series_per_kind_and_keeps_no_unverified_snapshot() {
    use std::process::Command;
    real_restic();
    let (dir, host) = fixture();
    let auth = Credentials {
        password: "fixture".into(),
        aws: None,
    };
    let settings = Settings {
        keep_days: 4,
        ..Settings::default()
    };
    let location = host.repository(&settings).unwrap();
    let restic = |args: &[&str]| {
        let output = Command::new(&host.restic)
            .args(["--repo", &location, "--json"])
            .args(args)
            .env("RESTIC_PASSWORD", "fixture")
            .current_dir(dir.path().join("project"))
            .output()
            .unwrap();
        assert!(output.status.success());
        output.stdout
    };
    restic(&["init"]);
    // As a run leaves it whose restore check failed.
    restic(&["backup", "--tag", "iii-unverified", "."]);
    for days in 1..=6 {
        let time = (chrono::Local::now() - chrono::Duration::days(days))
            .format("%Y-%m-%d %H:%M:%S")
            .to_string();
        let name = format!("host-{days}");
        for tag in ["iii-online", "iii-coordinated"] {
            restic(&[
                "backup", "--host", &name, "--time", &time, "--tag", tag, ".",
            ]);
        }
    }
    Repository {
        host: &host,
        auth: &auth,
        location: location.clone(),
    }
    .run(&settings, backup::restic::Mode::Online, Status::default())
    .unwrap();
    for (tag, count) in [
        ("iii-online", 4),
        ("iii-coordinated", 6),
        ("iii-unverified", 0),
    ] {
        let list: Vec<serde_json::Value> =
            serde_json::from_slice(&restic(&["snapshots", "--tag", tag])).unwrap();
        assert_eq!(list.len(), count, "{tag}");
    }
}

#[test]
fn a_database_outside_data_is_copied_with_its_wal_pages_too() {
    let (_dir, host) = fixture();
    let skill = host.project.join("skills/notes");
    fs::create_dir_all(&skill).unwrap();
    let db = Connection::open(skill.join("notes.db")).unwrap();
    db.execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE t(n); INSERT INTO t VALUES (7)")
        .unwrap();
    snapshot::stage(&host).unwrap();
    let copy = host.home.join("staged/project/skills/notes");
    assert!(!copy.join("notes.db-wal").exists());
    let n: i64 = Connection::open(copy.join("notes.db"))
        .unwrap()
        .query_row("SELECT n FROM t", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 7);
}

#[test]
fn a_restored_database_that_is_damaged_fails_the_check() {
    let (_dir, host) = fixture();
    Connection::open(host.project.join("data/app.db"))
        .unwrap()
        .execute_batch("PRAGMA page_size=4096; CREATE TABLE t(n); INSERT INTO t VALUES (7)")
        .unwrap();
    snapshot::stage(&host).unwrap();
    let root = host.home.join("staged");
    snapshot::validate(&root).unwrap();
    let copy = root.join("project/data/app.db");
    let mut bytes = fs::read(&copy).unwrap();
    // The second page holds the table. The header stays as it was.
    bytes[4096..8192].fill(0xff);
    fs::write(&copy, bytes).unwrap();
    assert!(snapshot::validate(&root).is_err());
}

#[test]
fn keys_and_tokens_are_skipped_and_a_false_database_fails_the_run() {
    let (_dir, host) = fixture();
    let data = host.project.join("data");
    for name in ["master.key", "manager-token", "work.tmp", "kept"] {
        fs::write(data.join(name), "test").unwrap();
    }
    snapshot::stage(&host).unwrap();
    let names: Vec<_> = fs::read_dir(host.home.join("staged/project/data"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(names, ["kept"]);
    for name in ["a.db", "a.sqlite", "a.sqlite3"] {
        fs::write(data.join(name), "not a database").unwrap();
        assert!(snapshot::stage(&host).is_err(), "{name}");
        fs::remove_file(data.join(name)).unwrap();
    }
}

#[test]
fn files_that_people_gave_to_a_worker_are_copied_byte_for_byte() {
    use std::os::unix::fs::symlink;
    let (dir, host) = fixture();
    let shared = dir.path().join("shared.db");
    Connection::open(&shared)
        .unwrap()
        .execute_batch("CREATE TABLE t(n); INSERT INTO t VALUES (7)")
        .unwrap();
    let whole = fs::read(&shared).unwrap();
    // As a long file ends up in pieces: the header speaks of more pages.
    let piece = &whole[..whole.len() / 2];
    let data = host.project.join("data");
    let folders = [
        "storage/buckets/files",
        "session-manager/attachments/s_1",
        "chat-server/files/one",
        "chat-client/team/files",
        "canvas/plan/assets/img",
        "canvas/plan/objects/ab",
        "stories/shop/files",
        "shell/turns/objects/ab",
        "iii-cloud/runs/one/left/tests",
        "tailscale/files",
        "browser/downloads",
    ];
    for folder in folders {
        fs::create_dir_all(data.join(folder)).unwrap();
        fs::write(data.join(folder).join("whole"), &whole).unwrap();
        fs::write(data.join(folder).join("0"), piece).unwrap();
        fs::write(data.join(folder).join("notes.db"), "no database").unwrap();
        fs::write(data.join(folder).join("theirs.key"), "a key").unwrap();
    }
    // A build of `stories` links its checkout to the live one.
    let checkout = data.join("stories/shop/worktrees/abc");
    fs::create_dir_all(&checkout).unwrap();
    symlink(dir.path(), checkout.join("node_modules")).unwrap();
    // The worker's own database beside them is still one.
    let own = Connection::open(data.join("chat-client/team/chat.db")).unwrap();
    own.execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE t(n); INSERT INTO t VALUES (7)")
        .unwrap();

    snapshot::stage(&host).unwrap();
    let root = host.home.join("staged");
    snapshot::validate(&root).unwrap();
    let copy = root.join("project/data");
    for folder in folders {
        let read = |name| fs::read(copy.join(folder).join(name)).unwrap();
        assert!(read("whole") == whole, "{folder}");
        assert!(read("0") == piece, "{folder}");
        assert_eq!(read("notes.db"), b"no database", "{folder}");
        assert_eq!(read("theirs.key"), b"a key", "{folder}");
    }
    assert!(!copy.join("chat-client/team/chat.db-wal").exists());
    let rows = Connection::open(copy.join("chat-client/team/chat.db"))
        .unwrap()
        .query_row("SELECT n FROM t", [], |r| r.get::<_, i64>(0));
    assert_eq!(rows.unwrap(), 7);

    assert!(!copy.join("stories/shop/worktrees").exists());

    // Anywhere else such a piece is a damaged database.
    fs::write(data.join("chat-server/0"), piece).unwrap();
    let error = format!("{:#}", snapshot::stage(&host).unwrap_err());
    assert!(error.contains("chat-server/0"), "{error}");
}

/// Write version `n` of an object as the storage worker does.
fn put(dir: &std::path::Path, key: usize, n: usize) {
    let data = format!("{key}-{n}.data");
    fs::write(dir.join(&data), "object").unwrap();
    let json = serde_json::json!({ "data_file": data }).to_string();
    let temp = dir.join(format!("{key}.json-{n}"));
    fs::write(&temp, json).unwrap();
    fs::rename(temp, dir.join(format!("{key}.json"))).unwrap();
    if n > 0 {
        fs::remove_file(dir.join(format!("{key}-{}.data", n - 1))).unwrap();
    }
}

#[test]
fn an_object_replaced_during_the_copy_keeps_its_data() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let (_dir, host) = fixture();
    let shard = "data/storage/buckets/files/objects/aa";
    let objects = host.project.join(shard);
    fs::create_dir_all(&objects).unwrap();
    for key in 0..50 {
        put(&objects, key, 0);
    }
    let stop = AtomicBool::new(false);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            for n in 1.. {
                for key in 0..50 {
                    put(&objects, key, n);
                }
                if stop.load(Ordering::Relaxed) {
                    break;
                }
            }
        });
        let results: Vec<_> = (0..20)
            .map(|_| {
                snapshot::stage(&host)?;
                snapshot::validate(&host.home.join("staged"))
            })
            .collect();
        stop.store(true, Ordering::Relaxed);
        for result in results {
            result.unwrap();
        }
    });
    let copy = host.home.join("staged/project").join(shard);
    assert!((0..50).all(|key| copy.join(format!("{key}.json")).is_file()));

    // One whose data is lost cannot be backed up, or pass the restore check.
    let data = |dir: &std::path::Path| {
        let json = fs::read(dir.join("7.json")).unwrap();
        let json: serde_json::Value = serde_json::from_slice(&json).unwrap();
        dir.join(json["data_file"].as_str().unwrap())
    };
    fs::remove_file(data(&copy)).unwrap();
    assert!(snapshot::validate(&host.home.join("staged")).is_err());
    fs::remove_file(data(&objects)).unwrap();
    assert!(snapshot::stage(&host).is_err());
}

#[test]
#[ignore = "needs restic in TEST_RESTIC"]
fn damage_that_the_cache_would_hide_fails_the_restore_check() {
    real_restic();
    let (_dir, host) = fixture();
    // Without contents, the repository holds nothing but directory listings.
    fs::write(host.project.join("worker-compose.yaml"), "").unwrap();
    let auth = Credentials {
        password: "fixture".into(),
        aws: None,
    };
    let settings = Settings::default();
    let repo = Repository {
        host: &host,
        auth: &auth,
        location: host.repository(&settings).unwrap(),
    };
    let done = repo
        .run(&settings, backup::restic::Mode::Online, Status::default())
        .unwrap();
    repo.rehearse(&done.snapshot).unwrap();
    let mut packs = 0;
    for shard in fs::read_dir(host.home.join("repository/data")).unwrap() {
        for pack in fs::read_dir(shard.unwrap().path()).unwrap() {
            let pack = pack.unwrap().path();
            let size = pack.metadata().unwrap().len();
            // Restic makes packs read-only.
            fs::remove_file(&pack).unwrap();
            fs::write(&pack, vec![0; size as usize]).unwrap();
            packs += 1;
        }
    }
    assert!(packs > 0);
    assert!(repo.rehearse(&done.snapshot).is_err());
}

#[test]
fn a_database_left_in_the_middle_of_a_write_fails_until_it_is_opened_again() {
    let (dir, host) = fixture();
    let source = dir.path().join("app.db");
    let writer = Connection::open(&source).unwrap();
    // Too little cache for the change, so part of it is in the file already.
    writer
        .execute_batch(
            "CREATE TABLE t(b);
             WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM c WHERE x<500)
             INSERT INTO t SELECT zeroblob(3000) FROM c;
             PRAGMA cache_size=1; PRAGMA cache_spill=1;
             BEGIN; UPDATE t SET b=randomblob(3000);",
        )
        .unwrap();
    let copy = host.project.join("data/app.db");
    fs::copy(&source, &copy).unwrap();
    fs::copy(
        dir.path().join("app.db-journal"),
        host.project.join("data/app.db-journal"),
    )
    .unwrap();
    assert!(snapshot::stage(&host).is_err());
    let rows: i64 = Connection::open(&copy)
        .unwrap()
        .query_row("SELECT count(*) FROM t WHERE b=zeroblob(3000)", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(rows, 500);
    snapshot::stage(&host).unwrap();
}
