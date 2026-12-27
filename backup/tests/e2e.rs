//! A whole backup and recovery with nothing replaced: a released engine with
//! its `configuration` and Compose, the `secrets`, `cron`, `state`, `storage`
//! and `queue` workers of this repository, and restic. Only the external secret
//! store is this test's own, because no worker here provides one.
//!
//! It needs the absolute paths `III_ENGINE_BIN`, `III_SECRETS_BIN`,
//! `III_CRON_BIN`, `III_STATE_BIN`, `III_STORAGE_BIN`, `III_QUEUE_BIN` and
//! `TEST_RESTIC`. CI runs it with `cargo test -- --ignored`.
use base64::{Engine as _, engine::general_purpose::STANDARD};
use chrono::{Timelike, Utc};
use iii_sdk::{
    CallAction, CallRequest, IIIClient, InitOptions, RegisterFunction, errors::Error,
    register_worker, runtime::WorkerMetadata,
};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    env, fs,
    io::Write,
    net::{TcpListener, TcpStream},
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tempfile::TempDir;

struct Process(Child);

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Process {
    fn terminate(mut self) {
        // SAFETY: the process is not reaped yet, so its PID is its own.
        assert_eq!(unsafe { libc::kill(self.0.id() as i32, libc::SIGTERM) }, 0);
        let begin = Instant::now();
        loop {
            if let Some(status) = self.0.try_wait().unwrap() {
                return assert!(status.success());
            }
            assert!(begin.elapsed() < Duration::from_secs(20), "did not stop");
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

fn binary(name: &str) -> PathBuf {
    let path = env::var_os(name).unwrap_or_else(|| panic!("set {name}"));
    assert!(Path::new(&path).is_absolute(), "{name} must be absolute");
    path.into()
}

struct World {
    dir: TempDir,
    port: u16,
}

/// What the external store keeps: the name and value of each reference.
type Store = Arc<Mutex<BTreeMap<String, (String, String)>>>;

impl World {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        for name in ["home", "engine", "project/data"] {
            fs::create_dir_all(dir.path().join(name)).unwrap();
        }
        let world = Self { dir, port };
        fs::write(
            world.path("engine/config.yaml"),
            format!(
                "workers:\n  - name: iii-worker-manager\n    config:\n      host: 127.0.0.1\n      port: {port}\n"
            ),
        )
        .unwrap();
        world
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    /// A command that sees nothing of this machine's own iii and secrets.
    fn command(&self, program: impl AsRef<Path>, folder: &str) -> Command {
        let mut cmd = Command::new(program.as_ref());
        cmd.env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", self.path("home"))
            .env("III_URL", format!("ws://127.0.0.1:{}", self.port))
            .env("III_COMPOSE_DIR", self.path("project"))
            .env("III_TELEMETRY_ENABLED", "false")
            .env("OTEL_ENABLED", "false")
            .env("TZ", "UTC")
            .env("BACKUP_RESTIC", binary("TEST_RESTIC"))
            .current_dir(self.path(folder))
            .stdin(Stdio::null());
        cmd
    }

    fn start(&self, name: &str, cmd: &mut Command) -> Process {
        let log = fs::File::options()
            .create(true)
            .append(true)
            .open(self.path(&format!("{name}.log")))
            .unwrap();
        cmd.stdout(log.try_clone().unwrap()).stderr(log);
        Process(cmd.spawn().unwrap_or_else(|e| panic!("{name}: {e}")))
    }

    /// `state`, `storage` and `queue` with their data in `project`.
    fn data_workers(&self, project: &Path) -> [Process; 3] {
        [
            ("state", "III_STATE_BIN"),
            ("storage", "III_STORAGE_BIN"),
            ("queue", "III_QUEUE_BIN"),
        ]
        .map(|(name, path)| {
            let mut cmd = self.command(binary(path), "project");
            self.start(
                name,
                cmd.current_dir(project).env("III_COMPOSE_DIR", project),
            )
        })
    }

    /// The worker as Compose starts it, for the project that `file` declares.
    fn backup_of(&self, file: &Path) -> Process {
        self.start(
            "backup",
            self.command(env!("CARGO_BIN_EXE_backup"), "project")
                .env("III_COMPOSE_FILE", file)
                .env("III_COMPOSE_NAMESPACE", "daemon"),
        )
    }

    fn backup(&self) -> Process {
        self.backup_of(&self.path("project/worker-compose.yaml"))
    }

    fn logs(&self) -> String {
        [
            "engine", "compose", "secrets", "cron", "state", "storage", "queue", "backup",
        ]
        .map(|name| {
            let text = fs::read_to_string(self.path(&format!("{name}.log")));
            format!("== {name}\n{}", text.unwrap_or_default())
        })
        .concat()
    }
}

async fn call(iii: &IIIClient, function: &str, payload: Value) -> Result<Value, Error> {
    iii.call(CallRequest {
        function_id: function.into(),
        payload,
        action: None,
        timeout_ms: Some(120_000),
    })
    .await
}

/// Call until the answer is good. A worker that is still starting has none.
async fn until(iii: &IIIClient, function: &str, good: impl Fn(&Value) -> bool) -> Value {
    let begin = Instant::now();
    let mut last = String::new();
    while begin.elapsed() < Duration::from_secs(180) {
        match call(iii, function, json!({})).await {
            Ok(value) if good(&value) => return value,
            other => last = format!("{other:?}"),
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    panic!("{function} did not get there: {last}");
}

fn keep(iii: &IIIClient) -> Store {
    let store = Store::default();
    let hidden = || json!({"internal":true});
    let items = store.clone();
    iii.register_function(
        "keeper::secrets::put",
        RegisterFunction::new_async(move |input: Value| {
            let mut items = items.lock().unwrap();
            let reference = format!("item-{}", items.len());
            let text = |key: &str| input[key].as_str().unwrap().to_owned();
            items.insert(reference.clone(), (text("name"), text("value")));
            async move { Ok::<_, Error>(json!({"reference":reference})) }
        })
        .metadata(hidden()),
    );
    let items = store.clone();
    iii.register_function(
        "keeper::secrets::get",
        RegisterFunction::new_async(move |input: Value| {
            let items = items.lock().unwrap();
            let reply = match items.get(input["reference"].as_str().unwrap()) {
                Some((name, value)) if input["name"] == *name => json!({"value":value}),
                _ => json!({"error":{"code":"SECRET_NOT_FOUND","message":"none"}}),
            };
            async move { Ok::<_, Error>(reply) }
        })
        .metadata(hidden()),
    );
    store
}

fn stored(store: &Store, prefix: &str) -> String {
    let items = store.lock().unwrap();
    let item = items.values().find(|(name, _)| name.starts_with(prefix));
    item.unwrap_or_else(|| panic!("no {prefix}")).1.clone()
}

const OBJECTS: usize = 20;

/// Replace every object of the bucket over and over, until `stop`. Each holds
/// its own key and how many times it was written. Returns the last number.
async fn replace(iii: Arc<IIIClient>, stop: Arc<AtomicBool>) -> usize {
    let mut n = 0;
    loop {
        for key in 0..OBJECTS {
            let body = STANDARD.encode(format!("{key}:{n}"));
            let object = json!({"bucket":"files","key":format!("k/{key}"),"body_base64":body});
            call(&iii, "storage::putObject", object).await.unwrap();
        }
        if stop.load(Ordering::Relaxed) {
            return n;
        }
        n += 1;
    }
}

fn number(path: &Path) -> i64 {
    let db = Connection::open(path).unwrap();
    db.query_row("SELECT n FROM t", [], |row| row.get(0))
        .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs an iii engine, five other workers and restic"]
async fn a_lost_project_comes_back_from_the_repository_and_the_store_alone() {
    let world = World::new();
    let result = tokio::spawn(recovery(Arc::new(world))).await;
    result.unwrap();
}

/// Print what every process said if the test fails.
struct Logs(Arc<World>);

impl Drop for Logs {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("{}", self.0.logs());
        }
    }
}

async fn recovery(world: Arc<World>) {
    let _logs = Logs(world.clone());
    let project = world.path("project");
    // Compose lists these workers. The test starts them itself.
    let declare = |file: &Path, names: &[&str]| {
        let list = names.iter().map(|name| {
            format!("  {name}:\n    worker: path://.\n    scripts:\n      run: \"true\"\n")
        });
        let text = format!("containers:\n{}", list.collect::<String>());
        fs::write(file, text).unwrap();
    };
    declare(&project.join("worker-compose.yaml"), &["backup", "state"]);
    let with_storage = world.path("engine/worker-compose.yaml");
    declare(&with_storage, &["backup", "storage"]);
    let live = Connection::open(project.join("data/app.db")).unwrap();
    live.execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE t(n); INSERT INTO t VALUES (41);")
        .unwrap();

    let mut engine = world.command(binary("III_ENGINE_BIN"), "engine");
    engine.args(["--config", "config.yaml", "--no-update-check"]);
    let _engine = world.start("engine", &mut engine);
    let begin = Instant::now();
    while TcpStream::connect(("127.0.0.1", world.port)).is_err() {
        assert!(begin.elapsed() < Duration::from_secs(60), "no engine");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let iii = Arc::new(register_worker(
        &format!("ws://127.0.0.1:{}", world.port),
        InitOptions {
            metadata: Some(WorkerMetadata {
                name: "keeper".into(),
                ..WorkerMetadata::default()
            }),
            ..InitOptions::default()
        },
    ));
    let store = keep(&iii);
    let _secrets = world.start(
        "secrets",
        &mut world.command(binary("III_SECRETS_BIN"), "project"),
    );
    until(&iii, "secrets::list", |_| true).await;
    let mut compose = world.command(binary("III_ENGINE_BIN"), "project");
    compose.args(["compose", "--namespace", "daemon"]);
    let _compose = world.start("compose", &mut compose);

    // `storage` does not run yet. That is fine if Compose says that the project
    // has none, and until Compose answers nobody can say.
    let worker = world.backup();
    until(&iii, "backup::status", |_| true).await;
    let begin = Instant::now();
    loop {
        let refused = call(&iii, "backup::run", json!({})).await.unwrap_err();
        if refused.code() == Some("EXTERNAL_STORE_REQUIRED") {
            break;
        }
        assert_eq!(refused.code(), Some("STORAGE_NOT_RUNNING"), "{refused}");
        assert!(begin.elapsed() < Duration::from_secs(60), "no Compose");
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    worker.terminate();

    // Not if Compose lists one.
    let ask = CallRequest {
        function_id: "compose::status".into(),
        payload: json!({"file":&with_storage}),
        action: None,
        timeout_ms: Some(30_000),
    };
    let listed = iii.call(ask.namespace("daemon")).await.unwrap();
    assert_eq!(listed["containers"][1]["container"], "storage");
    let worker = world.backup_of(&with_storage);
    until(&iii, "backup::status", |_| true).await;
    let refused = call(&iii, "backup::run", json!({})).await.unwrap_err();
    assert_eq!(refused.code(), Some("STORAGE_NOT_RUNNING"), "{refused}");
    worker.terminate();
    let [state, storage, queue] = world.data_workers(&project);
    until(&iii, "state::list_groups", |_| true).await;
    until(&iii, "queue::topics", |_| true).await;
    // A job that fails, and so stays in its queue, until `open`.
    let open = Arc::new(AtomicBool::new(false));
    let shipped = Arc::new(Mutex::new(Vec::new()));
    let (may_ship, list) = (open.clone(), shipped.clone());
    iii.register_function(
        "keeper::ship",
        RegisterFunction::new_async(move |job: Value| {
            let done = may_ship.load(Ordering::Relaxed);
            if done {
                list.lock().unwrap().push(job["order"].clone());
            }
            async move {
                done.then(|| json!({"ok":true}))
                    .ok_or_else(|| Error::Handler("not yet".into()))
            }
        })
        .metadata(json!({"internal":true})),
    );
    let retries = json!({"queue":"shipping","config":{"max_retries":50,"backoff_ms":100}});
    call(&iii, "queue::define", retries).await.unwrap();
    until(&iii, "storage::listBuckets", |_| true).await;
    let objects_in = |folder: &str| {
        json!({"id":"storage","value":{
            "providers":{"local":{"data_dir":folder}},
            "buckets":{"files":{"provider":"local"}}}})
    };
    let elsewhere = objects_in("elsewhere");
    call(&iii, "configuration::set", elsewhere).await.unwrap();
    let files = |list: &Value| list.to_string().contains("files");
    until(&iii, "storage::listBuckets", files).await;

    // Objects that the snapshot would not hold are not passed over.
    let worker = world.backup();
    until(&iii, "backup::status", |_| true).await;
    let refused = call(&iii, "backup::run", json!({})).await.unwrap_err();
    assert_eq!(refused.code(), Some("STORAGE_MOVED"), "{refused}");
    let settings = objects_in("data/storage");
    call(&iii, "configuration::set", settings).await.unwrap();
    // It follows a moment later, so write until an object arrives here.
    let objects = project.join("data/storage/buckets/files/objects");
    let arrived = || fs::read_dir(&objects).is_ok_and(|mut list| list.next().is_some());
    let begin = Instant::now();
    while !arrived() {
        assert!(begin.elapsed() < Duration::from_secs(60), "still elsewhere");
        let object = json!({"bucket":"files","key":"first","body_base64":""});
        call(&iii, "storage::putObject", object).await.unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let stop = Arc::new(AtomicBool::new(false));
    let writer = tokio::spawn(replace(iii.clone(), stop.clone()));

    // Without an external store the worker says so, and writes nothing.
    let refused = call(&iii, "backup::run", json!({})).await.unwrap_err();
    assert_eq!(refused.code(), Some("EXTERNAL_STORE_REQUIRED"), "{refused}");
    assert!(!project.join(".backup/repository").exists());
    let status = call(&iii, "secrets::status", json!({})).await.unwrap();
    let token = fs::read_to_string(status["manager"]["token_file"].as_str().unwrap()).unwrap();
    let settings = json!({"id":"secrets","value":{"data_dir":"data/secrets","key_file":null,
        "env_file":".env","backend":{"provider":"worker","worker":"keeper"}}});
    call(&iii, "configuration::set", settings).await.unwrap();
    // `secrets` follows its settings a moment later, so do as the error says
    // until the new store is in use.
    let begin = Instant::now();
    let online = loop {
        assert!(begin.elapsed() < Duration::from_secs(60), "no new store");
        let secret = json!({"name":"BACKUP_REPOSITORY_PASSWORD","manager_token":token.trim()});
        call(&iii, "secrets::delete", secret).await.unwrap();
        match call(&iii, "backup::run", json!({})).await {
            Ok(status) => break status,
            Err(e) => assert_eq!(e.code(), Some("EXTERNAL_STORE_REQUIRED"), "{e}"),
        }
    };
    assert!(online["failure"].is_null());
    call(&iii, "backup::rehearse", json!({})).await.unwrap();

    // The daily backup starts by itself, through the real cron worker.
    let problem = |status: &Value| status["schedule_problem"].is_string();
    until(&iii, "backup::status", problem).await;
    let _cron = world.start(
        "cron",
        &mut world.command(binary("III_CRON_BIN"), "project"),
    );
    until(&iii, "backup::status", |status| !problem(status)).await;
    let now = Utc::now();
    // Half a minute away or more, so that the new schedule is there in time.
    let soon = now + chrono::TimeDelta::seconds(if now.second() < 30 { 60 } else { 120 });
    let daily_at = soon.format("%H:%M").to_string();
    let settings =
        json!({"id":"backup","value":{"destination":"local","daily_at":daily_at,"keep_days":14}});
    call(&iii, "configuration::set", settings).await.unwrap();
    let before = online["last_backup"].as_u64().unwrap();
    let daily = until(&iii, "backup::status", |status| {
        status["running"] == false && status["last_backup"].as_u64().unwrap() > before
    })
    .await;
    assert!(daily["failure"].is_null());
    assert!(project.join(".backup/scheduled").exists());

    // A planned shutdown adds state and queue.
    call(&iii, "backup::prepare", json!({})).await.unwrap();
    stop.store(true, Ordering::Relaxed);
    let written = writer.await.unwrap();
    assert!(written > 0);
    // After the preparation, so that only the checkpoint can hold it.
    let order = json!({"scope":"orders","key":"7","value":{"paid":true}});
    call(&iii, "state::set", order).await.unwrap();
    iii.call(CallRequest {
        function_id: "keeper::ship".into(),
        payload: json!({"order":7}),
        action: Some(CallAction::Enqueue {
            queue: "shipping".into(),
        }),
        timeout_ms: Some(30_000),
    })
    .await
    .unwrap();
    worker.terminate();
    state.terminate();
    queue.terminate();
    let checkpoint = world
        .command(env!("CARGO_BIN_EXE_backup"), "project")
        .arg("--checkpoint")
        .status()
        .unwrap();
    assert!(checkpoint.success());
    let _worker = world.backup();
    until(&iii, "backup::status", |_| true).await;
    let full = call(&iii, "backup::finish", json!({})).await.unwrap();
    assert_eq!(full["coordinated_stores"], json!(["state", "queue"]));
    let full = full["coordinated_snapshot"].as_str().unwrap();

    // From here on only the repository and the store are used.
    let password = stored(&store, "BACKUP_REPOSITORY_PASSWORD");
    let restore = |snapshot: &str| {
        let target = world.path(&format!("restored-{snapshot}"));
        let status = Command::new(binary("TEST_RESTIC"))
            .env("RESTIC_PASSWORD", &password)
            .arg("--repo")
            .arg(project.join(".backup/repository"))
            .args(["restore", snapshot, "--no-cache", "--verify", "--quiet"])
            .arg("--target")
            .arg(&target)
            .status()
            .unwrap();
        assert!(status.success());
        target.join("project/data")
    };
    let copy = restore(daily["snapshot"].as_str().unwrap());
    assert_eq!(number(&copy.join("app.db")), 41);
    assert!(!copy.join("state").exists());
    let copy = restore(full);
    assert_eq!(number(&copy.join("app.db")), 41);

    // The workers themselves read what was restored. The live data is gone, so
    // that they cannot find it there instead.
    storage.terminate();
    fs::remove_dir_all(project.join("data")).unwrap();
    assert!(shipped.lock().unwrap().is_empty());
    open.store(true, Ordering::Relaxed);
    let _restored = world.data_workers(copy.parent().unwrap());
    until(&iii, "state::list_groups", |list| {
        list.to_string().contains("orders")
    })
    .await;
    let order = json!({"scope":"orders","key":"7"});
    let order = call(&iii, "state::get", order).await.unwrap();
    assert_eq!(order, json!({"paid":true}));
    let begin = Instant::now();
    while shipped.lock().unwrap().is_empty() {
        assert!(begin.elapsed() < Duration::from_secs(60), "the job is lost");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(shipped.lock().unwrap()[0], 7);
    until(&iii, "storage::listBuckets", files).await;
    for key in 0..OBJECTS {
        let object = json!({"bucket":"files","key":format!("k/{key}")});
        let object = call(&iii, "storage::getObject", object).await.unwrap();
        let body = STANDARD
            .decode(object["body_base64"].as_str().unwrap())
            .unwrap();
        let body = String::from_utf8(body).unwrap();
        let n = body.strip_prefix(&format!("{key}:")).expect("its own data");
        assert!(n.parse::<usize>().unwrap() <= written);
    }

    let keys = world.path("keys");
    fs::DirBuilder::new().mode(0o700).create(&keys).unwrap();
    let mut recover = world
        .command(env!("CARGO_BIN_EXE_backup"), "project")
        .arg("--recover-key")
        .arg(copy.join("secrets/vault.json"))
        .arg(&keys)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let envelope = stored(&store, "BACKUP_VAULT_");
    writeln!(recover.stdin.take().unwrap(), "{password}\n{envelope}").unwrap();
    assert!(recover.wait().unwrap().success());
    let key = fs::read_dir(&keys).unwrap().next().unwrap().unwrap();
    let original = world.path("home/.config/iii/secrets").join(key.file_name());
    let text = |path: PathBuf| fs::read_to_string(path).unwrap().trim().to_owned();
    assert_eq!(text(key.path()), text(original));

    assert!(!world.logs().contains(&password));
}
