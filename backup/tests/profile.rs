//! How restic gets its S3 sign-in. The ignored test needs restic and rclone,
//! which serves S3 there, by their absolute paths in `TEST_RESTIC` and
//! `TEST_RCLONE`. CI runs it with `cargo test -- --ignored`.
use backup::{
    Host, Settings, Status,
    keys::Credentials,
    restic::{Mode, Repository},
};
use std::{
    fs,
    net::{TcpListener, TcpStream},
    os::unix::fs::PermissionsExt,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

#[test]
fn restic_can_read_its_s3_profile_twice_without_credentials_in_the_environment() {
    let dir = tempfile::tempdir().unwrap();
    let stub = dir.path().join("restic");
    fs::write(
        &stub,
        r#"#!/bin/sh
set -eu
test -z "${AWS_ACCESS_KEY_ID-}${AWS_SECRET_ACCESS_KEY-}${RESTIC_PASSWORD-}"
test -p "$AWS_SHARED_CREDENTIALS_FILE"
read -r password
test "$password" = fixture
for read in first second; do
    test "$(cat "$AWS_SHARED_CREDENTIALS_FILE")" = '[default]
aws_access_key_id = example
aws_secret_access_key = fixture+/='
done
while [ "$1" != --target ]; do shift; done
mkdir -p "$2/project"
echo 'containers: {}' > "$2/project/worker-compose.yaml"
"#,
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
    let mut auth = Credentials {
        password: "fixture".into(),
        aws: Some(("example".into(), "fixture+/=".into())),
    };
    let restore = |auth: &Credentials| {
        Repository {
            host: &host,
            location: "s3:https://example.invalid/bucket".into(),
            auth,
        }
        .rehearse(&"a".repeat(64))
    };
    restore(&auth).unwrap();
    assert!(fs::read_dir(&host.home).unwrap().next().is_none());
    auth.aws = Some(("example".into(), "two\nlines".into()));
    assert!(restore(&auth).is_err());
}

struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
#[ignore = "needs restic in TEST_RESTIC and rclone in TEST_RCLONE"]
fn restic_signs_in_to_an_s3_server_with_the_profile() {
    let binary = |name: &str| std::env::var_os(name).unwrap_or_else(|| panic!("set {name}"));
    let dir = tempfile::tempdir().unwrap();
    let bucket = dir.path().join("s3/bucket");
    fs::create_dir_all(&bucket).unwrap();
    let address = {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap()
    };
    let log = dir.path().join("rclone.log");
    let _server = Server(
        Command::new(binary("TEST_RCLONE"))
            .args(["serve", "s3", "--auth-key", "example,fixture+/=", "--addr"])
            .arg(address.to_string())
            .arg(dir.path().join("s3"))
            .env_clear()
            .env("HOME", dir.path())
            .stdin(Stdio::null())
            .stderr(fs::File::create(&log).unwrap())
            .spawn()
            .unwrap(),
    );
    let begin = Instant::now();
    while TcpStream::connect(address).is_err() {
        let waited = begin.elapsed() < Duration::from_secs(30);
        assert!(waited, "{}", fs::read_to_string(&log).unwrap());
        std::thread::sleep(Duration::from_millis(50));
    }
    // The server refuses a request that is not signed.
    let mut plain = TcpStream::connect(address).unwrap();
    plain
        .set_read_timeout(Some(Duration::from_secs(30)))
        .unwrap();
    std::io::Write::write_all(
        &mut plain,
        b"GET /bucket HTTP/1.1\r\nHost: test\r\nConnection: close\r\n\r\n",
    )
    .unwrap();
    let mut answer = String::new();
    std::io::Read::read_to_string(&mut plain, &mut answer).unwrap();
    assert!(answer.starts_with("HTTP/1.1 403"), "{answer}");

    let host = Host {
        project: dir.path().join("project"),
        home: dir.path().join("backup"),
        restic: binary("TEST_RESTIC").into(),
        extra: Default::default(),
        approved: vec![],
        prepare: None,
        omit_buckets: vec![],
        omit_stores: vec![],
    };
    host.initialize().unwrap();
    fs::create_dir_all(host.project.join("data")).unwrap();
    fs::write(host.project.join("worker-compose.yaml"), "containers: {}").unwrap();
    fs::write(host.project.join("data/note"), "kept").unwrap();
    let auth = Credentials {
        password: "fixture".into(),
        aws: Some(("example".into(), "fixture+/=".into())),
    };
    let repo = Repository {
        host: &host,
        // Settings accept https only. This one is on the loopback.
        location: format!("s3:http://{address}/bucket"),
        auth: &auth,
    };
    // Every restic command of a run: create, save, restore, tag and prune.
    let settings = Settings::default();
    let first = repo
        .run(&settings, Mode::Online, Status::default())
        .unwrap();
    let second = repo.run(&settings, Mode::Online, first.clone()).unwrap();
    assert_ne!(first.snapshot, second.snapshot);
    repo.recheck(second).unwrap();
    assert!(bucket.join("config").is_file());
    assert_eq!(fs::read_dir(bucket.join("snapshots")).unwrap().count(), 2);
}
