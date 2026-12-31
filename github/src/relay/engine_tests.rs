//! The two workers' checks on a real engine: who may open a relay here, and who
//! may have the `ide` worker clone with the account. GitHub is made up.
//!
//! They need an engine (`III_ENGINE_BIN`), and the second one a built `ide`
//! worker (`III_IDE_BIN`). Without them they are skipped, or fail when
//! `III_E2E_REQUIRE` is set.
//!
//! A clone from its start to the finished folder is not in here: it is begun on
//! the console's page, and that needs a browser.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU16, Ordering};

use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{InitOptions, register_worker};

use super::testing::*;
use super::*;

const SOON: Duration = Duration::from_secs(30);

fn program(variable: &str) -> Option<PathBuf> {
    let program = std::env::var_os(variable).map(PathBuf::from);
    if program.is_none() {
        let needed = std::env::var_os("III_E2E_REQUIRE").is_some();
        assert!(!needed, "{variable} has to name a program");
        eprintln!("[skip] {variable} is not set");
    }
    program
}

/// A program of the test's, with everything it writes in `home`. It ends with
/// the test.
struct Running(Child);

impl Running {
    fn start(program: &Path, args: &[&str], home: &Path, log: &str) -> Self {
        let log = std::fs::File::create(home.join(log)).unwrap();
        let mut command = Command::new(program);
        for (name, _) in std::env::vars_os() {
            if name.to_string_lossy().starts_with("III_") {
                command.env_remove(name);
            }
        }
        let child = command
            .args(args)
            .current_dir(home)
            .env("HOME", home)
            .env("XDG_CONFIG_HOME", home)
            .env("III_TELEMETRY_ENABLED", "false")
            .stdin(Stdio::null())
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .spawn();
        Self(child.unwrap_or_else(|why| panic!("{}: {why}", program.display())))
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A port for an engine, which takes it a moment later. None of those that the
/// system hands out by itself: until then one of them could go to the GitHub of
/// the test beside this one, and this one's workers would knock there.
fn engine_port() -> u16 {
    static TRIED: AtomicU16 = AtomicU16::new(0);
    let first = 20_000 + u16::try_from(std::process::id() % 1_000).unwrap() * 10;
    loop {
        let port = first + TRIED.fetch_add(1, Ordering::SeqCst);
        if std::net::TcpListener::bind(("127.0.0.1", port)).is_ok() {
            return port;
        }
    }
}

/// An engine of its own, with this worker on it.
struct World {
    home: tempfile::TempDir,
    url: String,
    github: GitHub,
    relays: Arc<Relays>,
    own: IIIClient,
    _engine: Running,
}

impl World {
    async fn new(engine: &Path) -> Self {
        let home = tempfile::tempdir().unwrap();
        let port = engine_port();
        let config = home.path().join("config.yaml");
        let workers = format!(
            "workers:\n  - name: iii-worker-manager\n    config:\n      host: 127.0.0.1\n      port: {port}\n"
        );
        std::fs::write(&config, workers).unwrap();
        let args = ["--no-update-check", "--config", config.to_str().unwrap()];
        let engine = Running::start(engine, &args, home.path(), "engine.log");
        let url = format!("ws://127.0.0.1:{port}");

        let own = worker(&url, "github");
        let config = crate::config::Config {
            token: TOKEN.into(),
            ..Default::default()
        };
        let github = GitHub::new();
        let cell = crate::configuration::config_cell(config);
        let relays = register_with(&own, &cell, github.relays());
        let world = Self {
            home,
            url,
            github,
            relays,
            own,
            _engine: engine,
        };
        world.until_there_is("github", OPEN_ID).await;
        world
    }

    fn log(&self, name: &str) -> String {
        std::fs::read_to_string(self.home.path().join(name)).unwrap_or_default()
    }

    /// Not for a repository, and not who somebody is: for nothing.
    fn github_was_not_asked(&self) {
        let asked = self.github.asked.lock().unwrap();
        let heads: Vec<_> = asked.iter().map(|ask| &ask.head).collect();
        assert!(heads.is_empty(), "GitHub was asked: {heads:#?}");
    }

    /// Until the engine knows the worker and its function.
    async fn until_there_is(&self, name: &str, function: &str) {
        let known = async {
            loop {
                let workers = ask(&self.own, "engine::workers::list", json!({})).await;
                let functions = ask(
                    &self.own,
                    "engine::functions::list",
                    json!({ "include_internal": true }),
                )
                .await;
                let is_there = |list: Result<Value, _>, text: &str| {
                    let text = Value::from(text).to_string();
                    list.is_ok_and(|list| list.to_string().contains(&text))
                };
                if is_there(workers, name) && is_there(functions, function) {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        };
        let came = tokio::time::timeout(SOON, known).await;
        let logs = || format!("{}\n{}", self.log("engine.log"), self.log("ide.log"));
        assert!(came.is_ok(), "{name} did not come:\n{}", logs());
    }
}

fn worker(url: &str, name: &str) -> IIIClient {
    let metadata = WorkerMetadata {
        name: name.into(),
        pid: Some(std::process::id()),
        ..WorkerMetadata::default()
    };
    let options = InitOptions {
        metadata: Some(metadata),
        ..InitOptions::default()
    };
    register_worker(url, options)
}

fn request(function: &str, payload: Value) -> CallRequest {
    CallRequest {
        function_id: function.into(),
        payload,
        action: None,
        timeout_ms: Some(15_000),
    }
}

async fn ask(iii: &IIIClient, function: &str, payload: Value) -> Result<Value, Error> {
    iii.call(request(function, payload)).await
}

fn refusal(answer: Result<Value, Error>) -> (String, String) {
    match answer {
        Err(Error::Remote { code, message, .. }) => (code.to_string(), message),
        other => panic!("this is no refusal: {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn on_an_engine_git_fetches_for_the_ide_worker_and_for_no_other() {
    let Some(engine) = program("III_ENGINE_BIN") else {
        return;
    };
    let w = World::new(&engine).await;
    let open = json!({ "repository": "acme/web", "secret_sha256": hex::encode(hash()) });

    let other = worker(&w.url, "somebody");
    let (code, _) = refusal(ask(&other, OPEN_ID, open.clone()).await);
    assert_eq!(code, "not_for_this_caller");
    let (code, _) = refusal(ask(&other, CLOSE_ID, json!({ "id": "relay-1" })).await);
    assert_eq!(code, "not_for_this_caller");
    w.github_was_not_asked();

    // Stands in for the ide worker, which isn't running here.
    let ide = worker(&w.url, "ide");
    // The engine gets to know a worker's name a moment after it has connected,
    // and what is called before that comes from somebody without one.
    w.until_there_is("ide", OPEN_ID).await;
    let opened = ask(&ide, OPEN_ID, open).await.unwrap();
    assert_eq!(
        opened["repository"],
        json!({ "id": 42, "full_name": "acme/web" })
    );
    let port = u16::try_from(opened["port"].as_u64().unwrap()).unwrap();
    let clone = ["clone", "-q", "https://github.com/acme/web", "web"];
    let cloned = fetch(w.home.path(), &clone, way_in(port)).await;
    assert!(cloned.status.success(), "{}", printed(&cloned));
    assert!(w.home.path().join("web/app.txt").exists());

    let id = json!({ "id": opened["id"] });
    let closed = ask(&ide, CLOSE_ID, id).await.unwrap();
    assert_eq!(closed, json!({ "closed": true }));
    let gone = tokio::net::TcpStream::connect(("127.0.0.1", port)).await;
    assert!(gone.is_err());
    w.relays.close_all().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_an_engine_the_ide_worker_clones_for_no_script_and_no_agent() {
    let (Some(engine), Some(ide)) = (program("III_ENGINE_BIN"), program("III_IDE_BIN")) else {
        return;
    };
    const CLONE: &str = "shell::repository::clone-with-account";
    let w = World::new(&engine).await;
    let config = w.home.path().join("none.yaml");
    let args = ["--config", config.to_str().unwrap(), "--url", &w.url];
    let _ide = Running::start(&ide, &args, w.home.path(), "ide.log");
    w.until_there_is("ide", CLONE).await;
    // The real one is who `only_ide` lets in, and nobody else here is.
    let all = ask(&w.own, "engine::workers::list", json!({}))
        .await
        .unwrap();
    let workers = all["workers"].as_array().unwrap().iter();
    let let_in: Vec<_> = workers
        .filter(|one| is_ide(&all, one["id"].as_str().unwrap(), DEFAULT))
        .map(|one| &one["name"])
        .collect();
    assert_eq!(let_in, ["ide"]);

    let folder = w.home.path().join("web");
    let clone = json!({
        "url": "https://github.com/acme/web",
        "path": folder,
        "account": "github",
    });
    let script = worker(&w.url, "a-script");
    let agents = request(CLONE, clone.clone()).metadata(json!({ "__harness_session": "s_1" }));
    for answer in [ask(&script, CLONE, clone).await, script.call(agents).await] {
        let (code, message) = refusal(answer);
        assert_eq!(code, "S210", "{message}");
        assert!(message.contains("only the person"), "{message}");
    }
    // Nothing began: no folder, no clone that is noted, and GitHub was not asked,
    // which is the first thing a relay does when it opens.
    assert!(!folder.exists());
    let clones = ask(&script, "shell::repository::status", json!({})).await;
    assert_eq!(clones.unwrap(), json!({ "clones": [] }));
    w.github_was_not_asked();
}
