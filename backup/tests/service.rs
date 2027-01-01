//! Run the binary against a loopback engine that also answers for the
//! `configuration` and `secrets` workers, with a stub in place of restic. The
//! stub keeps each snapshot as a plain folder and logs every command.
use backup::keys;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use futures_util::{SinkExt, StreamExt};
use hmac::{Hmac, Mac};
use serde_json::{Value, json};
use sha2::Sha256;
use std::{
    collections::BTreeMap,
    fs,
    os::unix::{
        fs::{DirBuilderExt, PermissionsExt},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicU32, Ordering},
    time::{Duration, Instant},
};
use tempfile::TempDir;
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::{WebSocketStream, accept_async, tungstenite::Message};

const STUB: &str = r#"#!/bin/sh
set -eu
base=$(dirname "$0")
read -r password
while [ "$1" != --password-file ]; do echo "$1" >> "$base/options"; shift; done
if [ -n "${AWS_ACCESS_KEY_ID-}" ]; then echo "$AWS_ACCESS_KEY_ID $AWS_SECRET_ACCESS_KEY" > "$base/environment"; fi
if [ -n "${AWS_SHARED_CREDENTIALS_FILE-}" ]; then cat "$AWS_SHARED_CREDENTIALS_FILE" >> "$base/profile"; fi
shift 2
test "$1" = init || test -z "${AWS_ACCESS_KEY_ID-}"
echo "$*" >> "$base/log"
if [ -e "$base/hang-$1" ]; then
    echo $$ > "$base/pid"
    exec sleep 60
fi
case "$1" in
cat) test -e "$base/created" || exit 10 ;;
init)
    echo $$ > "$base/creating"
    while [ -e "$base/slow" ]; do sleep 0.1; done
    touch "$base/created"
    ;;
backup)
    n=$(ls "$base/snapshots" | wc -l)
    id=$(printf %064d "$n")
    cp -R . "$base/snapshots/$id"
    echo "{\"snapshot_id\":\"$id\",\"total_bytes_processed\":7}"
    ;;
tag) echo "{\"message_type\":\"changed\",\"old_snapshot_id\":\"$4\",\"new_snapshot_id\":\"$4\"}" ;;
restore)
    test ! -e "$base/broken" || exit 1
    cp -R "$base/snapshots/$2/." "$6"
    ;;
esac
"#;

struct Worker(Child);

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Fixture {
    dir: TempDir,
    listener: TcpListener,
    /// Name, consumers, backend and value of each secret.
    secrets: BTreeMap<String, (Value, Option<&'static str>, String)>,
    backend: Option<&'static str>,
    daily_at: &'static str,
    /// How many of the next reads of the settings find none.
    lost: usize,
    destination: &'static str,
    prepare: Option<PathBuf>,
    /// Where the secrets worker keeps its vault, in the project.
    vault: &'static str,
    /// What the storage worker lists, if it runs.
    storage: Option<Value>,
    /// More of the worker's environment.
    env: Vec<(&'static str, String)>,
    /// The settings entry as the worker last registered it.
    entry: Option<Value>,
}

struct Running {
    worker: Worker,
    socket: WebSocketStream<TcpStream>,
}

impl Fixture {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("restic/snapshots")).unwrap();
        fs::create_dir_all(dir.path().join("project/data")).unwrap();
        fs::write(
            dir.path().join("project/worker-compose.yaml"),
            "containers: {}",
        )
        .unwrap();
        let this = Self {
            dir,
            listener: TcpListener::bind("127.0.0.1:0").await.unwrap(),
            secrets: BTreeMap::new(),
            backend: Some("keeper"),
            daily_at: "",
            lost: 0,
            destination: "local",
            prepare: None,
            vault: "data/secrets/vault.json",
            storage: Some(json!({"buckets":[]})),
            env: vec![],
            entry: None,
        };
        script(&this.restic("restic"), STUB);
        this.vault();
        this
    }

    /// A vault and its key file, as the secrets worker creates them.
    fn vault(&self) {
        let mut mac = Hmac::<Sha256>::new_from_slice(&KEY).unwrap();
        mac.update(b"iii-secrets/key-check/v1");
        let check = format!("{:x}", mac.finalize().into_bytes());
        let vault = self.project("data/secrets/vault.json");
        fs::create_dir_all(vault.parent().unwrap()).unwrap();
        fs::write(
            vault,
            json!({"vault_id":VAULT,"key_check":&check[..16]}).to_string(),
        )
        .unwrap();
        let keys = self.dir.path().join("home/.config/iii/secrets");
        fs::create_dir_all(&keys).unwrap();
        let file = keys.join(format!("{VAULT}.key"));
        fs::write(&file, STANDARD.encode(KEY)).unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
    }

    fn restic(&self, name: &str) -> PathBuf {
        self.dir.path().join("restic").join(name)
    }

    fn project(&self, name: &str) -> PathBuf {
        self.dir.path().join("project").join(name)
    }

    fn log(&self) -> String {
        fs::read_to_string(self.restic("log")).unwrap_or_default()
    }

    fn command(&self) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_backup"));
        cmd.env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", self.dir.path().join("home"))
            // Not absolute, so the vault key is under HOME, as secrets reads it.
            .env("XDG_CONFIG_HOME", "relative")
            // Relative to the project.
            .env("BACKUP_RESTIC", "../restic/restic")
            .env("BACKUP_DESTINATIONS", json!([S3, SFTP]).to_string())
            .env("OTEL_ENABLED", "false")
            .env(
                "III_URL",
                format!("ws://{}", self.listener.local_addr().unwrap()),
            )
            .current_dir(self.project(""))
            .stdin(Stdio::null());
        if let Some(program) = &self.prepare {
            cmd.env("BACKUP_PREPARE", program);
        }
        cmd.envs(self.env.iter().map(|(name, value)| (name, value)));
        cmd
    }

    /// Start the worker and wait until it has registered its functions.
    async fn start(&mut self) -> Running {
        // In a process group of its own, as Compose starts a worker.
        let worker = Worker(self.command().process_group(0).spawn().unwrap());
        let (stream, _) = self.listener.accept().await.unwrap();
        let mut socket = accept_async(stream).await.unwrap();
        let hello = json!({
            "type":"workerregistered","worker_id":"backup-test",
            "features":["observe.v1","observe.v2","local-dispatch.v1"]
        });
        socket
            .send(Message::Text(hello.to_string().into()))
            .await
            .unwrap();
        let mut running = Running { worker, socket };
        self.serve(&mut running, |frame| {
            frame["type"] == "registerfunction" && frame["id"] == "backup::status"
        })
        .await;
        running
    }

    /// Answer the worker until a frame satisfies `done`, and return that frame.
    async fn serve(&mut self, running: &mut Running, done: impl Fn(&Value) -> bool) -> Value {
        tokio::time::timeout(Duration::from_secs(60), async {
            loop {
                let Message::Text(text) = running.socket.next().await.unwrap().unwrap() else {
                    continue;
                };
                let frame: Value = serde_json::from_str(&text).unwrap();
                if frame["type"] == "invokefunction" && frame["invocation_id"].is_string() {
                    let result = self.answer(frame["function_id"].as_str().unwrap(), &frame["data"]);
                    let mut reply = json!({"type":"invocationresult","invocation_id":frame["invocation_id"],
                        "function_id":frame["function_id"]});
                    let missing = result == MISSING;
                    reply[if missing { "error" } else { "result" }] = if missing {
                        json!({"code":MISSING,"message":"not here"})
                    } else {
                        result
                    };
                    running
                        .socket
                        .send(Message::Text(reply.to_string().into()))
                        .await
                        .unwrap();
                }
                if done(&frame) {
                    return frame;
                }
            }
        })
        .await
        .expect("the worker did not answer")
    }

    fn answer(&mut self, function: &str, data: &Value) -> Value {
        let name = data["name"].as_str().unwrap_or_default();
        match function {
            "configuration::ensure" => {
                // Projects commit this entry. A run must not change it.
                assert!(self.log().is_empty() || self.entry.as_ref() == Some(data));
                self.entry = Some(data.clone());
                json!({"action":"preserved"})
            }
            "storage::listBuckets" => self.storage.clone().unwrap_or(MISSING.into()),
            "configuration::get" if self.lost > 0 => {
                self.lost -= 1;
                json!({})
            }
            "configuration::get" => {
                json!({"value":{"daily_at":self.daily_at,"keep_days":9,"destination":self.destination}})
            }
            "secrets::status" => json!({"vault_path":self.project(self.vault)}),
            "secrets::get" => match self.secrets.get(name) {
                Some((consumers, backend, _)) => {
                    json!({"name":name,"consumers":consumers,"backend":backend})
                }
                None => Value::Null,
            },
            "secrets::compare-and-set" => {
                assert_eq!(data["expected"], Value::Null);
                assert!(!self.secrets.contains_key(name));
                let value = data["value"].as_str().unwrap().to_owned();
                self.secrets.insert(
                    name.into(),
                    (data["consumers"].clone(), self.backend, value),
                );
                json!({"swapped":true})
            }
            "secrets::resolve" => {
                let name = data["ref"]
                    .as_str()
                    .unwrap()
                    .strip_prefix("secret://")
                    .unwrap();
                json!({"name":name,"value":self.secrets[name].2})
            }
            other => panic!("unexpected call: {other}"),
        }
    }

    async fn send(&self, running: &mut Running, function: &str, mut data: Value) -> String {
        // Its own ID, so that a late reply is not taken for that of the next call.
        let id = CALLS.fetch_add(1, Ordering::Relaxed);
        let id = format!("00000000-0000-0000-0000-{id:012}");
        // The engine adds this to every call.
        data["_caller_worker_id"] = "caller".into();
        let call =
            json!({"type":"invokefunction","invocation_id":id,"function_id":function,"data":data});
        running.frame(call).await;
        id
    }

    /// Call one of the worker's functions: its result, or the code of its error.
    async fn call(&mut self, running: &mut Running, function: &str) -> Result<Value, String> {
        self.call_with(running, function, json!({})).await
    }

    async fn call_with(
        &mut self,
        running: &mut Running,
        function: &str,
        data: Value,
    ) -> Result<Value, String> {
        let id = self.send(running, function, data).await;
        let frame = self
            .serve(running, |f| {
                f["type"] == "invocationresult" && f["invocation_id"] == id
            })
            .await;
        if frame["error"].is_null() {
            return Ok(frame["result"].clone());
        }
        assert!(frame["error"]["message"].as_str().unwrap().len() > 20);
        Err(frame["error"]["code"].as_str().unwrap().to_owned())
    }

    /// Deliver a tick of `cron::on-tick`: whether a backup ran.
    async fn tick(&mut self, running: &mut Running, time: &str) -> Value {
        let tick = json!({"observer_id":"daily","output":{"scheduled_time":time}});
        let reply = self.call_with(running, "backup::on-schedule", tick).await;
        reply.unwrap()["ran"].clone()
    }
}

/// What the engine answers for a function that no worker has.
const MISSING: &str = "function_not_found";
const S3: &str = "s3:https://example.invalid/bucket";
const SFTP: &str = "sftp:user@example.invalid:/backup";
const VAULT: &str = "12345678-1234-1234-1234-123456789012";
const KEY: [u8; 32] = [42; 32];
static CALLS: AtomicU32 = AtomicU32::new(1);

impl Running {
    async fn frame(&mut self, frame: Value) {
        let text = Message::Text(frame.to_string().into());
        self.socket.send(text).await.unwrap();
    }

    fn terminate(mut self) {
        let pid = self.worker.0.id().to_string();
        assert!(
            Command::new("kill")
                .args(["-TERM", &pid])
                .status()
                .unwrap()
                .success()
        );
        let begin = Instant::now();
        while self.worker.0.try_wait().unwrap().is_none() {
            // Compose kills a worker that takes ten seconds.
            assert!(begin.elapsed() < Duration::from_secs(9), "did not stop");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

fn script(path: &Path, text: &str) {
    fs::write(path, text).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}

/// Wait for the PID a script wrote before it started to hang.
async fn hanging(path: &Path) -> i32 {
    let begin = Instant::now();
    loop {
        if let Ok(text) = fs::read_to_string(path)
            && text.ends_with('\n')
        {
            return text.trim().parse().unwrap();
        }
        assert!(begin.elapsed() < Duration::from_secs(30));
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// A process whose parent ended first stays until the system reaps it.
async fn gone(pid: i32) {
    let begin = Instant::now();
    while alive(pid) {
        assert!(begin.elapsed() < Duration::from_secs(30));
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn alive(pid: i32) -> bool {
    // One that ended can wait for its parent, which not every container has.
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
    let ended = stat
        .rsplit_once(')')
        .is_some_and(|(_, rest)| rest.starts_with(" Z"));
    // SAFETY: signal 0 only checks whether the process exists.
    !ended && unsafe { libc::kill(pid, 0) == 0 }
}

#[tokio::test]
async fn a_backup_creates_its_password_keeps_the_vault_key_and_prunes_last() {
    let mut fixture = Fixture::new().await;
    let mut worker = fixture.start().await;
    let status = fixture.call(&mut worker, "backup::run").await.unwrap();
    assert_eq!(status["bytes"], 7);
    assert!(status["last_verified"].as_u64().unwrap() > 0);

    let (consumers, _, password) = &fixture.secrets["BACKUP_REPOSITORY_PASSWORD"];
    assert_eq!(consumers, &json!(["backup"]));
    let (consumers, _, envelope) = &fixture.secrets[&format!("BACKUP_VAULT_{VAULT}")];
    assert_eq!(consumers, &json!(["backup"]));
    assert_eq!(keys::unwrap(password, VAULT, envelope).unwrap(), KEY);

    let log = fixture.log();
    let names: Vec<_> = log.lines().map(|l| l.split(' ').next().unwrap()).collect();
    assert_eq!(
        names,
        [
            "cat", "init", "unlock", "backup", "restore", "tag", "forget", "forget"
        ]
    );
    assert!(log.contains("--keep-last 3 --keep-daily 9 --prune"));

    // A snapshot that does not restore fails the run and prunes nothing.
    fs::write(fixture.restic("broken"), "").unwrap();
    assert_eq!(
        fixture.call(&mut worker, "backup::run").await.unwrap_err(),
        "RESTORE_FAILED"
    );
    let log = fixture.log();
    assert_eq!(log.matches("forget").count(), 2);
    assert_eq!(log.matches("tag --set").count(), 1);
    assert_eq!(
        log.matches("backup --force --tag iii-unverified").count(),
        2
    );
    let failed = fixture.call(&mut worker, "backup::status").await.unwrap();
    let why = failed["failure"].as_str().unwrap();
    assert!(why.starts_with("The last backup failed: the snapshot could not be restored"));
    assert!(why.ends_with("(restic restore: exit code 1) [RESTORE_FAILED]"));
    assert_eq!(failed["snapshot"], status["snapshot"]);
    assert!(!fixture.project(".backup/staged").exists());

    // A check that passes does not make up for the failed backup, but it does
    // for a failed check.
    fs::remove_file(fixture.restic("broken")).unwrap();
    let checked = fixture.call(&mut worker, "backup::rehearse").await.unwrap();
    assert_eq!(checked["failure"], failed["failure"]);
    let done = fixture.call(&mut worker, "backup::run").await.unwrap();
    assert!(done["failure"].is_null());
    fs::write(fixture.restic("broken"), "").unwrap();
    assert_eq!(
        fixture
            .call(&mut worker, "backup::rehearse")
            .await
            .unwrap_err(),
        "RESTORE_FAILED"
    );
    let failed = fixture.call(&mut worker, "backup::status").await.unwrap();
    let why = failed["failure"].as_str().unwrap();
    assert!(why.starts_with("The last restore check failed: "));
    fs::remove_file(fixture.restic("broken")).unwrap();
    let checked = fixture.call(&mut worker, "backup::rehearse").await.unwrap();
    assert!(checked["failure"].is_null());

    // The secrets worker moved its vault, and left the old one behind.
    fs::copy(
        fixture.project("data/secrets/vault.json"),
        fixture.project("data/vault.json"),
    )
    .unwrap();
    fixture.vault = "data/vault.json";
    assert_eq!(
        fixture.call(&mut worker, "backup::run").await.unwrap_err(),
        "VAULT_MOVED"
    );
    fixture.vault = "data/secrets/vault.json";
    fixture.call(&mut worker, "backup::run").await.unwrap();

    // A key that is not in its default place cannot be kept either.
    let key = fixture
        .dir
        .path()
        .join(format!("home/.config/iii/secrets/{VAULT}.key"));
    fs::rename(&key, key.with_extension("moved")).unwrap();
    assert_eq!(
        fixture.call(&mut worker, "backup::run").await.unwrap_err(),
        "VAULT_KEY"
    );
    fs::rename(key.with_extension("moved"), &key).unwrap();

    // Without the vault in its place there is no key to keep a copy of.
    fs::remove_file(fixture.project("data/secrets/vault.json")).unwrap();
    assert_eq!(
        fixture.call(&mut worker, "backup::run").await.unwrap_err(),
        "VAULT_MOVED"
    );
}

#[tokio::test]
async fn a_password_that_is_not_safe_elsewhere_or_is_shared_stops_the_backup() {
    for (backend, consumers, code) in [
        (None, json!(["backup"]), "EXTERNAL_STORE_REQUIRED"),
        (Some("keeper"), json!(["backup", "other"]), "SECRET_SHARED"),
    ] {
        let mut fixture = Fixture::new().await;
        fixture.secrets.insert(
            "BACKUP_REPOSITORY_PASSWORD".into(),
            (consumers, backend, STANDARD.encode([1; 32])),
        );
        let mut worker = fixture.start().await;
        assert_eq!(
            fixture.call(&mut worker, "backup::run").await.unwrap_err(),
            code
        );
        assert_eq!(fixture.log(), "");
    }
}

#[tokio::test]
async fn the_environment_adds_an_export_and_leaves_out_a_bucket() {
    let mut fixture = Fixture::new().await;
    let export = fixture.dir.path().join("export");
    let program = fixture.dir.path().join("prepare");
    script(
        &program,
        &format!(
            "#!/bin/sh\nmkdir -p '{0}'\necho dump > '{0}/dump'\nsleep 60 &\necho $! > '{1}'\n",
            export.display(),
            fixture.restic("pid").display()
        ),
    );
    fixture.prepare = Some(program.clone());
    for bucket in ["media", "files"] {
        let path = fixture.project("data/storage/buckets").join(bucket);
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("object"), "x").unwrap();
    }
    fixture.env = vec![
        ("BACKUP_EXTRA", json!({"database":export}).to_string()),
        ("BACKUP_OMIT_BUCKETS", json!(["media"]).to_string()),
    ];
    let mut worker = fixture.start().await;
    let status = fixture.call(&mut worker, "backup::run").await.unwrap();
    let copy = fixture
        .restic("snapshots")
        .join(status["snapshot"].as_str().unwrap());
    assert_eq!(
        fs::read_to_string(copy.join("extra/database/dump")).unwrap(),
        "dump\n"
    );
    // What the program leaves behind could still write to its export.
    gone(hanging(&fixture.restic("pid")).await).await;
    let buckets = copy.join("project/data/storage/buckets");
    assert!(buckets.join("files/object").exists());
    assert!(!buckets.join("media").exists());

    // An export that failed may be half written.
    script(&program, "#!/bin/sh\nexit 1\n");
    assert_eq!(
        fixture.call(&mut worker, "backup::run").await.unwrap_err(),
        "PREPARE_FAILED"
    );
    assert_eq!(fixture.log().matches("backup --force").count(), 1);

    // One that cannot be opened is named, and not taken for a full disk.
    script(&program, "#!/bin/sh\n");
    fs::remove_dir_all(&export).unwrap();
    std::os::unix::fs::symlink(&export, &export).unwrap();
    assert_eq!(
        fixture.call(&mut worker, "backup::run").await.unwrap_err(),
        "SOURCE_UNREADABLE"
    );

    // An empty name would leave out every bucket.
    fixture.env = vec![("BACKUP_OMIT_BUCKETS", json!([""]).to_string())];
    let output = fixture.command().output().unwrap();
    assert!(!output.status.success());
}

#[tokio::test]
async fn objects_kept_outside_the_copied_folder_are_refused_or_left_out() {
    let cloud = json!({"name":"cloud","provider":"s3","bucket":"far"});
    let docs = json!({"name":"docs","provider":"local","bucket":"files"});
    let kept_in = |folder: &str| {
        Some(json!({"config_id":"its-entry","buckets":[cloud, docs],"local_data_dir":folder}))
    };
    let mut fixture = Fixture::new().await;
    // The folder it used before is still there.
    let old = fixture.project("data/storage/buckets/files");
    fs::create_dir_all(&old).unwrap();
    let mut worker = fixture.start().await;
    let elsewhere = fixture.dir.path().join("elsewhere");
    let elsewhere = elsewhere.to_str().unwrap();
    for moved in [elsewhere, "data/objects", "~/objects"] {
        fixture.storage = kept_in(moved);
        for function in ["backup::run", "backup::prepare"] {
            assert_eq!(
                fixture.call(&mut worker, function).await,
                Err("STORAGE_MOVED".into())
            );
        }
    }
    // It is down, or the project has none: only the host can say which.
    fixture.storage = None;
    for function in ["backup::run", "backup::prepare"] {
        assert_eq!(
            fixture.call(&mut worker, function).await,
            Err("STORAGE_NOT_RUNNING".into())
        );
    }
    // An older one does not say which folder it uses, or not even where its
    // settings are.
    for older in [
        json!({"config_id":"its-entry","buckets":[docs]}),
        json!({"buckets":[docs]}),
    ] {
        fixture.storage = Some(older);
        assert_eq!(
            fixture.call(&mut worker, "backup::run").await,
            Err("STORAGE_UNREADABLE".into())
        );
    }
    // Nothing was made for a backup that does not happen.
    assert_eq!(fixture.log(), "");
    assert!(fixture.secrets.is_empty());

    for good in [
        kept_in("data/storage"),
        kept_in("./data/../data/storage"),
        // Its home lies beside the project.
        kept_in("~/../project/data/storage"),
        // A cloud bucket has none.
        Some(json!({"config_id":"its-entry","buckets":[cloud]})),
    ] {
        fixture.storage = good;
        fixture.call(&mut worker, "backup::run").await.unwrap();
    }
    worker.terminate();

    fixture.storage = kept_in(elsewhere);
    fixture.env = vec![("BACKUP_OMIT_BUCKETS", json!(["files"]).to_string())];
    let mut worker = fixture.start().await;
    fixture.call(&mut worker, "backup::run").await.unwrap();
    worker.terminate();

    // Left out as a whole, it needs no answer.
    fixture.storage = None;
    fixture.env = vec![("BACKUP_OMIT_STORES", json!(["storage"]).to_string())];
    let mut worker = fixture.start().await;
    let done = fixture.call(&mut worker, "backup::run").await.unwrap();
    let copy = fixture
        .restic("snapshots")
        .join(done["snapshot"].as_str().unwrap())
        .join("project/data");
    assert!(copy.join("secrets").is_dir() && !copy.join("storage").exists());
    // It may have been added since, so the status says what is missing.
    assert_eq!(done["left_out"], json!(["storage"]));
}

#[tokio::test]
async fn approved_remote_destinations_are_used_and_any_other_is_refused() {
    let mut fixture = Fixture::new().await;
    for (name, value) in [
        ("BACKUP_ACCESS_KEY_ID", "example"),
        ("BACKUP_SECRET_ACCESS_KEY", "fixture+/="),
    ] {
        fixture.secrets.insert(
            name.into(),
            (json!(["backup"]), Some("keeper"), value.into()),
        );
    }
    // What backups to another repository left.
    let home = fixture.project(".backup");
    fs::DirBuilder::new().mode(0o700).create(&home).unwrap();
    fs::write(
        home.join("status.json"),
        r#"{"repository_id":"other","coordinated_snapshot":"old","checkpoint":5}"#,
    )
    .unwrap();
    let mut worker = fixture.start().await;
    let options = fixture.restic("options");

    fixture.destination = S3;
    let status = fixture.call(&mut worker, "backup::run").await.unwrap();
    assert_eq!(status["local_only"], false);
    assert_eq!(status["coordinated_snapshot"], "");
    assert_eq!(status["checkpoint"], 0);
    let used = fs::read_to_string(&options).unwrap();
    assert!(used.contains(&format!("--repo\n{S3}\n")));
    assert!(!used.contains("fixture"));
    let profile = fs::read_to_string(fixture.restic("profile")).unwrap();
    assert!(profile.contains("aws_access_key_id = example\n"));
    assert!(profile.contains("aws_secret_access_key = fixture+/=\n"));

    fs::remove_file(&options).unwrap();
    fs::remove_file(fixture.restic("profile")).unwrap();
    fixture.destination = SFTP;
    fixture.call(&mut worker, "backup::run").await.unwrap();
    let used = fs::read_to_string(&options).unwrap();
    assert!(used.contains(&format!("--repo\n{SFTP}\n")));
    assert!(used.contains("sftp.args=-oBatchMode=yes -oStrictHostKeyChecking=yes\n"));
    assert!(!fixture.restic("profile").exists());

    fs::remove_file(&options).unwrap();
    fixture.destination = "sftp:user@other.invalid:/backup";
    assert_eq!(
        fixture.call(&mut worker, "backup::run").await.unwrap_err(),
        "DESTINATION_NOT_APPROVED"
    );
    assert!(!options.exists());
}

/// The observer of `cron::on-tick` that the worker asks for: its id and expression.
async fn schedule(fixture: &mut Fixture, worker: &mut Running) -> (Value, String) {
    let frame = fixture
        .serve(worker, |f| {
            f["type"] == "observe" && f["source"]["function_id"] == "cron::on-tick"
        })
        .await;
    assert_eq!(frame["target"]["function_id"], "backup::on-schedule");
    let expression = frame["source"]["args"]["expression"].as_str().unwrap();
    (frame["id"].clone(), expression.to_owned())
}

#[tokio::test]
async fn the_daily_backup_follows_the_setting_and_the_clock_of_this_computer() {
    let mut fixture = Fixture::new().await;
    fixture.daily_at = "03:00";
    // One hour ahead of UTC in winter and two in summer.
    fixture.env = vec![("TZ", "Europe/Berlin".into())];
    let mut worker = fixture.start().await;
    let (id, expression) = schedule(&mut fixture, &mut worker).await;
    assert_eq!(expression, "0 0 1,2 * * *");

    // The engine accepts the observer once the cron worker is there.
    let status = fixture.call(&mut worker, "backup::status").await.unwrap();
    assert!(
        status["schedule_problem"]
            .as_str()
            .unwrap()
            .contains("cron")
    );
    worker
        .frame(json!({"type":"observeresult","id":id,"state":"active"}))
        .await;
    let status = fixture.call(&mut worker, "backup::status").await.unwrap();
    assert!(status["schedule_problem"].is_null());

    let summer = "2026-07-01T01:00:00+00:00";
    assert_eq!(fixture.tick(&mut worker, summer).await, true);
    // Once a day, also when the tick comes twice, and not at the winter time.
    assert_eq!(fixture.tick(&mut worker, summer).await, false);
    assert_eq!(
        fixture.tick(&mut worker, "2026-07-02T02:00:00Z").await,
        false
    );
    assert_eq!(
        fixture.tick(&mut worker, "2027-01-15T01:00:00Z").await,
        false
    );
    assert_eq!(
        fixture.tick(&mut worker, "2027-01-15T02:00:00Z").await,
        true
    );
    assert_eq!(fixture.log().matches("backup --force").count(), 2);
    assert_eq!(
        fixture
            .call_with(
                &mut worker,
                "backup::on-schedule",
                json!({"output":{"scheduled_time":"now"}})
            )
            .await
            .unwrap_err(),
        "INVALID_TICK"
    );

    // Another time replaces the schedule, and none ends it.
    fixture.daily_at = "04:30";
    let change = "backup::on-config-change";
    fixture.send(&mut worker, change, json!({})).await;
    let (second, expression) = schedule(&mut fixture, &mut worker).await;
    assert_eq!(expression, "0 30 2,3 * * *");
    fixture
        .serve(&mut worker, |f| f["type"] == "unobserve" && f["id"] == id)
        .await;
    assert_eq!(
        fixture.tick(&mut worker, "2026-07-03T01:00:00Z").await,
        false
    );
    fixture.daily_at = "";
    fixture.send(&mut worker, change, json!({})).await;
    fixture
        .serve(&mut worker, |f| {
            f["type"] == "unobserve" && f["id"] == second
        })
        .await;
    let status = fixture.call(&mut worker, "backup::status").await.unwrap();
    assert!(status["schedule_problem"].is_null());

    // A setting that is wrong for a while is reported and does not end the
    // schedule for good.
    for schedule_before in [false, true] {
        if schedule_before {
            fixture.daily_at = "05:00";
            fixture.send(&mut worker, change, json!({})).await;
            let (id, _) = schedule(&mut fixture, &mut worker).await;
            worker
                .frame(json!({"type":"observeresult","id":id,"state":"active"}))
                .await;
        }
        fixture.daily_at = "5:00";
        fixture.call(&mut worker, change).await.unwrap();
        let status = fixture.call(&mut worker, "backup::status").await.unwrap();
        let problem = status["schedule_problem"].as_str().unwrap();
        assert!(problem.ends_with("[INVALID_SETTINGS]"));
    }
    fixture.daily_at = "05:00";
    let summer = "2026-07-04T03:00:00Z";
    assert_eq!(fixture.tick(&mut worker, summer).await, true);
    // Nor does a read that fails at the very moment.
    fixture.lost = 1;
    let summer = "2026-07-05T03:00:00Z";
    assert_eq!(fixture.tick(&mut worker, summer).await, true);
    assert_eq!(fixture.lost, 0);
    let status = fixture.call(&mut worker, "backup::status").await.unwrap();
    assert!(status["schedule_problem"].is_null());
}

#[tokio::test]
async fn the_command_line_adds_state_and_queue_after_a_stop_or_discards_the_preparation() {
    let mut fixture = Fixture::new().await;
    for name in ["state", "queue"] {
        let path = fixture.project("data").join(name);
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("current"), name).unwrap();
    }
    let staged = fixture.project(".backup/staged");
    let mut worker = fixture.start().await;
    // A store that is not there is noticed before the project is stopped.
    let (queue, moved) = (fixture.project("data/queue"), fixture.project("moved"));
    fs::rename(&queue, &moved).unwrap();
    assert_eq!(
        fixture.call(&mut worker, "backup::prepare").await,
        Err("STORE_MISSING".into())
    );
    assert_eq!(fixture.log(), "");
    fs::rename(&moved, &queue).unwrap();
    let prepared = fixture.call(&mut worker, "backup::prepare").await.unwrap();
    assert_eq!(prepared["coordinated_snapshot"], "");
    assert!(!staged.join("project/data/state").exists());
    worker.terminate();
    assert!(
        fixture
            .command()
            .arg("--checkpoint")
            .status()
            .unwrap()
            .success()
    );

    let mut worker = fixture.start().await;
    let done = fixture.call(&mut worker, "backup::finish").await.unwrap();
    let id = done["coordinated_snapshot"].as_str().unwrap();
    assert_eq!(done["snapshot"], id);
    assert_eq!(done["coordinated_stores"], json!(["state", "queue"]));
    for name in ["state", "queue"] {
        let file = fixture
            .restic("snapshots")
            .join(id)
            .join("project/data")
            .join(name)
            .join("current");
        assert_eq!(fs::read_to_string(file).unwrap(), name);
    }
    assert!(!staged.exists());

    fixture.call(&mut worker, "backup::prepare").await.unwrap();
    assert_eq!(
        fixture.call(&mut worker, "backup::run").await.unwrap_err(),
        "CHECKPOINT_WAITING"
    );
    assert!(staged.exists());
    worker.terminate();
    assert!(
        fixture
            .command()
            .arg("--disarm")
            .status()
            .unwrap()
            .success()
    );
    assert!(!staged.exists());
    let mut worker = fixture.start().await;
    fixture.call(&mut worker, "backup::run").await.unwrap();
}

#[tokio::test]
async fn stopping_ends_the_preparation_or_restic_and_leaves_no_copy() {
    let mut fixture = Fixture::new().await;
    let program = fixture.dir.path().join("prepare");
    let pid = fixture.restic("pid");
    script(
        &program,
        // What it starts has to end as well.
        &format!(
            "#!/bin/sh\nsleep 60 &\necho $! > '{}'\nwait\n",
            pid.display()
        ),
    );
    fixture.prepare = Some(program.clone());
    let staged = fixture.project(".backup/staged");
    for restic in [false, true] {
        if restic {
            script(&program, "#!/bin/sh\n");
            fs::remove_file(&pid).unwrap();
            fs::write(fixture.restic("hang-backup"), "").unwrap();
        }
        let mut worker = fixture.start().await;
        fixture.send(&mut worker, "backup::run", json!({})).await;
        let process = tokio::select! {
            process = hanging(&pid) => process,
            _ = fixture.serve(&mut worker, |_| false) => unreachable!(),
        };
        assert_eq!(staged.exists(), restic);
        let status = fixture.call(&mut worker, "backup::status").await.unwrap();
        assert_eq!(status["running"], true);
        worker.terminate();
        gone(process).await;
        assert!(!staged.exists());
    }
    assert!(!fixture.log().contains("forget"));
}

#[tokio::test]
async fn a_preparation_ends_with_a_worker_that_is_killed() {
    let mut fixture = Fixture::new().await;
    let program = fixture.dir.path().join("prepare");
    let pid = fixture.restic("pid");
    script(
        &program,
        &format!(
            "#!/bin/sh\nsleep 60 &\necho $! > '{}'\nwait\n",
            pid.display()
        ),
    );
    fixture.prepare = Some(program);
    let mut worker = fixture.start().await;
    fixture.send(&mut worker, "backup::run", json!({})).await;
    let process = tokio::select! {
        process = hanging(&pid) => process,
        _ = fixture.serve(&mut worker, |_| false) => unreachable!(),
    };
    worker.worker.0.kill().unwrap();
    gone(process).await;
}

#[tokio::test]
async fn stopping_while_the_repository_is_created_does_not_break_it() {
    let mut fixture = Fixture::new().await;
    for (name, value) in [
        ("BACKUP_ACCESS_KEY_ID", "example"),
        ("BACKUP_SECRET_ACCESS_KEY", "fixture+/="),
    ] {
        let secret = (json!(["backup"]), Some("keeper"), value.into());
        fixture.secrets.insert(name.into(), secret);
    }
    fixture.destination = S3;
    fs::write(fixture.restic("slow"), "").unwrap();
    let creating = fixture.restic("creating");
    let mut worker = fixture.start().await;
    fixture.send(&mut worker, "backup::run", json!({})).await;
    tokio::select! {
        _ = hanging(&creating) => (),
        _ = fixture.serve(&mut worker, |_| false) => unreachable!(),
    }
    // Compose signals the whole group, which restic starts out in.
    let group = -(worker.worker.0.id() as i32);
    // SAFETY: the worker is not reaped yet, so its group still exists.
    assert_eq!(unsafe { libc::kill(group, libc::SIGTERM) }, 0);
    let begin = Instant::now();
    while worker.worker.0.try_wait().unwrap().is_none() {
        assert!(begin.elapsed() < Duration::from_secs(30));
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // The worker does not wait that long. Restic has its sign-in and goes on.
    let created = fixture.restic("created");
    assert!(!created.exists());
    fs::remove_file(fixture.restic("slow")).unwrap();
    let begin = Instant::now();
    while !created.exists() {
        assert!(begin.elapsed() < Duration::from_secs(30));
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let environment = fs::read_to_string(fixture.restic("environment")).unwrap();
    assert_eq!(environment, "example fixture+/=\n");
    assert!(!fixture.log().contains("backup"));
    let mut worker = fixture.start().await;
    fixture.call(&mut worker, "backup::run").await.unwrap();
}

#[tokio::test]
async fn starting_removes_the_copies_of_a_killed_run_and_reports_it() {
    let mut fixture = Fixture::new().await;
    let home = fixture.project(".backup");
    fs::DirBuilder::new().mode(0o700).create(&home).unwrap();
    for name in ["staged/project", ".tmpabc/project"] {
        fs::create_dir_all(home.join(name)).unwrap();
        fs::write(home.join(name).join("plain"), "copy").unwrap();
    }
    fs::write(
        home.join("status.json"),
        r#"{"running":true,"last_attempt":5}"#,
    )
    .unwrap();
    let mut worker = fixture.start().await;
    assert!(!home.join("staged").exists());
    assert!(!home.join(".tmpabc").exists());
    let status = fixture.call(&mut worker, "backup::status").await.unwrap();
    assert_eq!(status["running"], false);
    assert!(
        status["failure"]
            .as_str()
            .unwrap()
            .contains("[INTERRUPTED]")
    );
}
