#![cfg(all(feature = "test-fixtures", unix))]
//! Installing an agent of the public list, with a made-up registry, a
//! made-up publisher and the fake agent as its program. No network.

mod support;

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use acp_client::agent_path::PathSources;
use acp_client::cache::ProbeStatus;
use acp_client::config::{Origin, RawConfig};
use acp_client::manager::{Manager, ManagerOptions};
use acp_client::registry::fetch::{Fetch, Seen};
use acp_client::registry::install::{Latest, Progress, Step, Yes};
use acp_client::registry::own::Own;
use acp_client::registry::shelf::{Place, ShowRequest, Signer};
use acp_client::registry::signature::Signed;
use iii_sdk::protocol::Caller;
use iii_sdk::{InvocationCtx, scope};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use support::fake_agent::Scripted;
use support::{FakeHost, eventually, fast_run, options};
use tokio::sync::mpsc;

#[path = "registry/updates.rs"]
mod updates;

const HARNESS: &str = "acp-reg-made-up::harness::describe";
const PLATFORMS: [&str; 6] = [
    "darwin-aarch64",
    "darwin-x86_64",
    "linux-aarch64",
    "linux-aarch64-musl",
    "linux-x86_64",
    "linux-x86_64-musl",
];

/// It has the id of the list's agent, and wins over it.
static OWN: &[Own] = &[MADE_UP];
/// The same one in a later iii.
static LATER: &[Own] = &[Own {
    package: ("made-up", "1.1.0"),
    ..MADE_UP
}];
const MADE_UP: Own = Own {
    id: "made-up",
    name: "Made Up of iii",
    description: "",
    authors: &[],
    license: None,
    website: None,
    package: ("made-up", "1.0.0"),
    node: (22, 13),
    adapter: "// iii's own program\n",
    at: "III_MADE_UP",
    keeps: "III_MADE_UP_KEEPS",
    key: None,
    before: acp_client::before::Before::NONE,
    notes: &["It has a bill of its own."],
};

/// A publisher that has one version of one agent, a program with no archive.
struct Publisher {
    now: Mutex<(String, Vec<u8>)>,
    offline: AtomicBool,
    looks: std::sync::atomic::AtomicUsize,
    change: Mutex<Value>,
    pause: Mutex<Option<Arc<tokio::sync::Barrier>>>,
    /// What it sends instead of what the list says.
    sends: Mutex<Option<Vec<u8>>>,
    /// Its downloads begin and don't end.
    hangs: AtomicBool,
    /// The agent comes from npm instead, as this package.
    npm: AtomicBool,
    package: Mutex<&'static str>,
}

#[async_trait::async_trait]
impl Fetch for Publisher {
    async fn get(&self, _: &str, _: usize) -> Result<Vec<u8>, String> {
        self.looks.fetch_add(1, Ordering::SeqCst);
        if self.offline.load(Ordering::SeqCst) {
            return Err("Offline".into());
        }
        let (version, body) = self.now.lock().unwrap().clone();
        if self.npm.load(Ordering::SeqCst) {
            let package = *self.package.lock().unwrap();
            let npx = json!({"package": format!("{package}@{version}")});
            let agent = json!({"id": "made-up", "name": "Made Up", "version": version,
                "distribution": {"npx": npx}});
            return Ok(json!({"agents": [agent]}).to_string().into_bytes());
        }
        let mut file = json!({"archive": "https://example.com/made-up", "cmd": "./made-up",
            "sha256": format!("{:x}", Sha256::digest(body))});
        let change = self.change.lock().unwrap();
        if let Some(fields) = change.as_object() {
            for (field, value) in fields {
                file[field] = value.clone();
            }
        }
        let files = PLATFORMS.map(|platform| (platform.to_string(), file.clone()));
        let files: serde_json::Map<String, Value> = files.into_iter().collect();
        let agent = json!({"id": "made-up", "name": "Made Up", "version": version,
            "distribution": {"binary": files}});
        Ok(json!({"agents": [agent]}).to_string().into_bytes())
    }

    async fn look(&self, address: &str) -> Result<Seen, String> {
        Ok(Seen {
            address: address.into(),
            size: Some(self.now.lock().unwrap().1.len() as u64),
        })
    }

    async fn save(
        &self,
        address: &str,
        _: u64,
        to: mpsc::Sender<Vec<u8>>,
        progress: &(dyn Fn(u64) + Send + Sync),
    ) -> Result<Seen, String> {
        let pause = self.pause.lock().unwrap().take();
        if let Some(pause) = pause {
            pause.wait().await;
            pause.wait().await;
        }
        if self.hangs.load(Ordering::SeqCst) {
            to.send(b"#!".to_vec()).await.map_err(|e| e.to_string())?;
            progress(2);
            std::future::pending::<()>().await;
        }
        let sends = self.sends.lock().unwrap().clone();
        let body = sends.unwrap_or_else(|| self.now.lock().unwrap().1.clone());
        progress(body.len() as u64);
        to.send(body).await.map_err(|e| e.to_string())?;
        Ok(Seen {
            address: address.into(),
            size: None,
        })
    }
}

struct Desk {
    host: Arc<FakeHost>,
    publisher: Arc<Publisher>,
    agent: Scripted,
    /// The project's data, `acp-agents` of it.
    data: tempfile::TempDir,
    signer: Option<Signer>,
    /// iii's own agents.
    own: &'static [Own],
    /// The folder of a made-up npm.
    npm: tempfile::TempDir,
}

impl Desk {
    fn new() -> Self {
        let agent = Scripted::new(json!({}));
        let desk = Self {
            host: FakeHost::new(),
            publisher: Arc::new(Publisher {
                now: Mutex::new((String::new(), Vec::new())),
                sends: Mutex::default(),
                looks: Default::default(),
                offline: AtomicBool::new(false),
                change: Mutex::default(),
                pause: Mutex::default(),
                hangs: AtomicBool::new(false),
                npm: AtomicBool::new(false),
                package: Mutex::new("made-up"),
            }),
            agent,
            data: tempfile::tempdir().unwrap(),
            signer: None,
            own: &[],
            npm: tempfile::tempdir().unwrap(),
        };
        desk.releases("1.0.0");
        desk
    }

    /// The publisher's new version: the fake agent, with the version in it.
    fn releases(&self, version: &str) {
        let dir = tempfile::tempdir().unwrap();
        let program = self.agent.wrapper(dir.path(), "made-up");
        let mut body = std::fs::read(program).unwrap();
        body.extend(format!("# {version}\n").into_bytes());
        *self.publisher.now.lock().unwrap() = (version.into(), body);
    }

    /// The agent comes from npm, which installs it as the publisher has it.
    fn comes_from_npm(&self) {
        self.publisher.npm.store(true, Ordering::SeqCst);
        let at = self.npm.path().display();
        let package = *self.publisher.package.lock().unwrap();
        let script = format!(
            "#!/bin/sh\ncase \"$1\" in\ninstall) cp '{at}/lock' package-lock.json ;;\nci)\nmkdir -p node_modules/{package} node_modules/needed &&\ncp '{at}/agent' node_modules/{package}/agent &&\necho '{{}}' > node_modules/{package}/package.json &&\ncp '{at}/needed.json' node_modules/needed/package.json ;;\nesac\n"
        );
        std::fs::write(self.npm.path().join("npm"), script).unwrap();
        std::fs::write(
            self.npm.path().join("needed.json"),
            r#"{"scripts":{"install":"one"}}"#,
        )
        .unwrap();
        self.agent.wrapper(self.npm.path(), "agent");
        let runs = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(self.npm.path().join("npm"), runs).unwrap();
        self.npm_has("1.0.0");
    }

    /// The agent is iii's own, and npm has the library it needs. The Node of
    /// this computer is the fake agent, whatever file it is given.
    fn is_iii_s_own(&mut self, node: &str) {
        self.own = OWN;
        self.comes_from_npm();
        let real = self.agent.wrapper(self.npm.path(), "agent-node");
        let script = format!(
            "#!/bin/sh\ncase \"$1\" in\n--version) echo {node} ;;\n-p) echo linux x64 ;;\n*) cp \"$1\" '{}' && exec '{}' ;;\nesac\n",
            self.npm.path().join("ran").display(),
            real.display()
        );
        let node = self.npm.path().join("node");
        std::fs::write(&node, script).unwrap();
        std::fs::set_permissions(node, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// The version of the agent's one package npm would take now.
    fn npm_has(&self, needs: &str) {
        let sum = format!("sha512-{}==", "A".repeat(86));
        let package = |name: &str, version: &str| {
            json!({"version": version, "integrity": sum, "bin": {"agent": "agent"},
                "resolved": format!("https://registry.npmjs.org/{name}/-/{name}-{version}.tgz")})
        };
        let version = self.publisher.now.lock().unwrap().0.clone();
        let own = *self.publisher.package.lock().unwrap();
        let mut agent = package(own, &version);
        agent["dependencies"] = json!({"needed": "^1.0.0"});
        let mut needed = package("needed", needs);
        needed["hasInstallScript"] = json!(true);
        let lock = json!({"lockfileVersion": 3, "packages": {
            "": {"dependencies": {own: version}},
            format!("node_modules/{own}"): agent,
            "node_modules/needed": needed}});
        std::fs::write(self.npm.path().join("lock"), lock.to_string()).unwrap();
    }

    /// A worker just started on this project.
    async fn worker(&self) -> Arc<Manager> {
        let registry = Place {
            fetch: Some(self.publisher.clone()),
            folder: Some(self.data.path().to_path_buf()),
            own: self.own,
            signer: self.signer.clone(),
            // A new version shows at once.
            fresh: Some(Duration::ZERO),
            retry: Some(Duration::from_millis(50)),
        };
        // Its npm before any the computer has.
        let paths = PathSources {
            worker: Some(format!("{}:/usr/bin:/bin", self.npm.path().display())),
            ..PathSources::default()
        };
        let options = ManagerOptions {
            registry,
            paths,
            ..options(fast_run(), None)
        };
        let worker = Manager::new(self.host.clone(), options);
        worker.apply_config(RawConfig::from_value(&json!({}))).await;
        worker
    }

    /// The old worker stops, and a new one starts.
    async fn restart(&self, old: Arc<Manager>) -> Arc<Manager> {
        old.shutdown().await;
        self.worker().await
    }

    fn offered(&self) -> bool {
        self.host.registered_ids().contains(&HARNESS.to_string())
    }

    /// The folders of the agent's versions.
    fn folders(&self) -> Vec<PathBuf> {
        let own = std::fs::read_dir(self.data.path().join("made-up"));
        let mut found: Vec<PathBuf> = own
            .into_iter()
            .flatten()
            .map(|entry| entry.unwrap().path())
            .collect();
        found.sort();
        found
    }
}

impl Drop for Desk {
    /// Read-only folders would stay behind.
    fn drop(&mut self) {
        let mut open = std::process::Command::new("chmod");
        let _ = open.args(["-R", "u+rwX"]).arg(self.data.path()).status();
    }
}

fn request<T: serde::de::DeserializeOwned>(value: Value) -> T {
    serde_json::from_value(value).unwrap()
}

async fn fingerprint(worker: &Manager) -> String {
    let page = worker.registry_show(request::<ShowRequest>(json!({"id": "made-up"})));
    page.await.unwrap().fingerprint
}

/// Says yes to the page as it is now.
async fn install(worker: &Arc<Manager>) {
    let fingerprint = fingerprint(worker).await;
    let yes = request(json!({"id": "made-up", "fingerprint": fingerprint}));
    worker.registry_install(yes).await.unwrap();
}

/// How the agent's latest install stands.
fn standing(worker: &Manager) -> Progress {
    match worker.registry_status("made-up") {
        Latest::Known(progress) => progress,
        unknown => panic!("{unknown:?}"),
    }
}

async fn at(worker: &Manager, step: Step) -> Progress {
    eventually(&format!("the install is at {step:?}"), || async {
        standing(worker).step == step
    })
    .await;
    standing(worker)
}

/// The person looks at the version installed last.
async fn see(worker: &Arc<Manager>) {
    let agents = worker.registry_installed().await.unwrap().agents;
    let new = agents[0].new.as_ref().expect("one waits to be seen");
    let seen = json!({"id": "made-up", "fingerprint": new.fingerprint});
    worker.registry_seen(request(seen)).await.unwrap();
}

/// Asks the version before by its own fingerprint.
async fn go_back(worker: &Arc<Manager>) {
    let agents = worker.registry_installed().await.unwrap().agents;
    let before = agents[0].before.as_ref().expect("one came before");
    let back = json!({"id": "made-up", "fingerprint": before.fingerprint});
    worker.registry_back(request(back)).await.unwrap();
}

async fn remove(worker: &Arc<Manager>) -> Result<(), String> {
    let agent = request(json!({"id": "made-up"}));
    // iii keeps no key for it.
    let note = worker.registry_remove(agent).await?;
    assert_eq!(note, None);
    Ok(())
}

/// Publishes `version`, and installs it. Nobody has seen it yet.
async fn update(desk: &Desk, worker: &Arc<Manager>, version: &str) {
    desk.releases(version);
    install(worker).await;
    at(worker, Step::Done).await;
}

/// The versions that start, came before and wait to be seen.
async fn versions(worker: &Manager) -> [Option<String>; 3] {
    let agents = worker.registry_installed().await.unwrap().agents;
    let Some(agent) = agents.into_iter().next() else {
        return [None, None, None];
    };
    [agent.now, agent.before, agent.new].map(|v| v.map(|v| v.version))
}

fn some(version: &str) -> Option<String> {
    Some(version.into())
}

#[tokio::test]
async fn an_agent_is_offered_once_the_person_has_seen_it() {
    let desk = Desk::new();
    let worker = desk.worker().await;
    install(&worker).await;
    let done = at(&worker, Step::Done).await;
    assert_eq!(Some(done.bytes), done.size);
    assert_eq!(versions(&worker).await, [None, None, some("1.0.0")]);
    assert!(!desk.offered());

    see(&worker).await;
    assert_eq!(versions(&worker).await, [some("1.0.0"), None, None]);
    assert!(desk.offered());
    let program = desk.folders()[0].join("made-up");
    let mode = program.metadata().unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o500);

    // A restart has it from the record.
    let again = desk.restart(worker).await;
    assert!(again.entry("reg-made-up").await.is_some());
}

#[tokio::test]
async fn an_update_takes_over_when_seen_goes_back_and_is_removed() {
    let desk = Desk::new();
    let worker = desk.worker().await;
    install(&worker).await;
    at(&worker, Step::Done).await;
    see(&worker).await;
    let first = worker.entry("reg-made-up").await.unwrap();

    update(&desk, &worker, "2.0.0").await;
    // Chats keep the old one until the person looks.
    assert_eq!(
        versions(&worker).await,
        [some("1.0.0"), None, some("2.0.0")]
    );
    assert_eq!(worker.entry("reg-made-up").await.unwrap(), first);
    see(&worker).await;
    assert_eq!(
        versions(&worker).await,
        [some("2.0.0"), some("1.0.0"), None]
    );
    let second = worker.entry("reg-made-up").await.unwrap();
    assert_ne!(second.command, first.command);
    // So a conversation goes on in its agent session.
    assert_eq!(second.fingerprint(), first.fingerprint());

    go_back(&worker).await;
    assert_eq!(
        versions(&worker).await,
        [some("1.0.0"), some("2.0.0"), None]
    );
    assert_eq!(desk.folders().len(), 2);

    remove(&worker).await.unwrap();
    assert_eq!(versions(&worker).await, [None, None, None]);
    assert!(!desk.offered());
    eventually("its files are gone", || async { desk.folders().is_empty() }).await;
    remove(&worker).await.unwrap_err();
}

#[tokio::test]
async fn only_the_page_a_person_said_yes_to_is_installed() {
    let desk = Desk::new();
    let worker = desk.worker().await;
    let yes = fingerprint(&worker).await;
    let wrong = request(json!({"id": "made-up", "fingerprint": "another"}));
    let refused = worker.registry_install(wrong).await.unwrap_err();
    assert!(refused.contains("changed since you looked"), "{refused}");
    let chat = json!({"id": "made-up", "fingerprint": yes, "session_id": "s1"});
    let refused = worker.registry_install(request(chat)).await.unwrap_err();
    assert!(refused.contains("Only a person"), "{refused}");
    let chat = json!({"id": "made-up", "session_id": "s1"});
    worker.registry_remove(request(chat)).await.unwrap_err();
    let none = json!({"id": "made-up", "step": "unknown"});
    assert_eq!(json!(worker.registry_status("made-up")), none);

    // The publisher sends something else than the list says.
    let mut other = desk.publisher.now.lock().unwrap().1.clone();
    *other.last_mut().unwrap() = b' ';
    *desk.publisher.sends.lock().unwrap() = Some(other);
    install(&worker).await;
    let failed = at(&worker, Step::Failed).await;
    assert!(failed.problem.unwrap().contains("checksum"));
    assert_eq!(versions(&worker).await, [None, None, None]);
    // Told until the person has seen it.
    let told = || async { worker.registry_installed().await.unwrap().installs };
    assert_eq!(told().await.len(), 1);
    let seen = json!({"id": "made-up", "fingerprint": failed.fingerprint});
    worker.registry_stop(request(seen)).await.unwrap();
    assert!(told().await.is_empty());
    eventually("nothing is left of it", || async {
        desk.folders().is_empty()
    })
    .await;
}

#[tokio::test]
async fn a_program_nobody_signed_waits_for_a_second_yes() {
    let mut desk = Desk::new();
    desk.signer = Some(Arc::new(|_| Box::pin(async { Ok(None) })));
    let worker = desk.worker().await;
    let answer = |of: &str, start: bool| {
        request(json!({"id": "made-up", "fingerprint": of, "start": start}))
    };
    let mut fingerprint = String::new();
    for (start, step) in [(false, Step::Failed), (true, Step::Done)] {
        install(&worker).await;
        fingerprint = at(&worker, Step::Unsigned).await.fingerprint;
        // A click on the page of another version.
        worker.registry_answer(answer("another", true)).unwrap_err();
        let running = worker.registry_installed().await.unwrap().installs;
        assert_eq!(running.len(), 1);
        assert_eq!(running[0].fingerprint, fingerprint);
        // It has not run.
        assert_eq!(desk.agent.log().len(), 0);
        worker.registry_answer(answer(&fingerprint, start)).unwrap();
        at(&worker, step).await;
        // The person's own no is nothing to tell them of.
        let told = worker.registry_installed().await.unwrap().installs;
        assert!(told.is_empty(), "{told:?}");
    }
    let late = answer(&fingerprint, true);
    worker.registry_answer(late).unwrap_err();

    // One somebody signed needs none, and says who.
    let mut desk = Desk::new();
    desk.signer = Some(Arc::new(|_| {
        Box::pin(async {
            Ok(Some(Signed {
                name: "Example Inc.".into(),
                team: None,
            }))
        })
    }));
    let worker = desk.worker().await;
    install(&worker).await;
    at(&worker, Step::Done).await;
    let agents = worker.registry_installed().await.unwrap().agents;
    let signed = agents[0].new.as_ref().unwrap().signed.as_deref();
    assert_eq!(signed, Some("Example Inc."));
}

#[tokio::test]
async fn a_version_that_does_not_start_leaves_the_old_one() {
    let desk = Desk::new();
    let worker = desk.worker().await;
    install(&worker).await;
    at(&worker, Step::Done).await;
    see(&worker).await;

    let broken = b"#!/bin/sh\nexit 3\n".to_vec();
    *desk.publisher.now.lock().unwrap() = ("2.0.0".into(), broken);
    install(&worker).await;
    let failed = at(&worker, Step::Failed).await.problem.unwrap();
    assert!(failed.contains("didn't start"), "{failed}");
    assert_eq!(versions(&worker).await, [some("1.0.0"), None, None]);
    eventually("only the old one is left", || async {
        desk.folders().len() == 1
    })
    .await;
}

#[tokio::test]
async fn a_changed_program_does_not_start() {
    let desk = Desk::new();
    let worker = desk.worker().await;
    install(&worker).await;
    at(&worker, Step::Done).await;
    see(&worker).await;
    worker.probe("reg-made-up").await.unwrap();

    let program = desk.folders()[0].join("made-up");
    let open = std::fs::Permissions::from_mode(0o700);
    std::fs::set_permissions(&program, open).unwrap();
    let started = desk.agent.log().len();
    std::fs::write(&program, "#!/bin/sh\necho made up\n").unwrap();
    let row = worker.probe("reg-made-up").await.unwrap();
    assert!(row.detail.unwrap().contains("Install it again"));
    assert_eq!(desk.agent.log().len(), started);
}

#[tokio::test]
async fn a_click_on_another_version_changes_nothing() {
    let desk = Desk::new();
    let worker = desk.worker().await;
    install(&worker).await;
    at(&worker, Step::Done).await;
    let another = || request(json!({"id": "made-up", "fingerprint": "another"}));
    let refused = worker.registry_seen(another()).await.unwrap_err();
    assert!(refused.contains("Another version"), "{refused}");
    assert_eq!(versions(&worker).await, [None, None, some("1.0.0")]);
    see(&worker).await;
    update(&desk, &worker, "2.0.0").await;
    see(&worker).await;
    worker.registry_back(another()).await.unwrap_err();
    assert_eq!(
        versions(&worker).await,
        [some("2.0.0"), some("1.0.0"), None]
    );
}

/// The same version once more mends a damaged one: the version before stays
/// the one to go back to.
#[tokio::test]
async fn a_repair_keeps_the_version_before() {
    let desk = Desk::new();
    let worker = desk.worker().await;
    install(&worker).await;
    at(&worker, Step::Done).await;
    see(&worker).await;
    update(&desk, &worker, "2.0.0").await;
    see(&worker).await;
    let damaged = worker.entry("reg-made-up").await.unwrap().command;
    install(&worker).await;
    at(&worker, Step::Done).await;
    see(&worker).await;
    assert_eq!(
        versions(&worker).await,
        [some("2.0.0"), some("1.0.0"), None]
    );
    assert_ne!(worker.entry("reg-made-up").await.unwrap().command, damaged);
}

/// Nor does an update make the damaged one the version to go back to.
#[tokio::test]
async fn an_update_of_a_damaged_agent_keeps_the_version_before_it() {
    let desk = Desk::new();
    let worker = desk.worker().await;
    install(&worker).await;
    at(&worker, Step::Done).await;
    see(&worker).await;
    update(&desk, &worker, "2.0.0").await;
    see(&worker).await;
    let damaged = worker.entry("reg-made-up").await.unwrap().command;
    std::fs::set_permissions(&damaged, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::write(&damaged, "#!/bin/sh\necho made up\n").unwrap();
    update(&desk, &worker, "3.0.0").await;
    see(&worker).await;
    assert_eq!(
        versions(&worker).await,
        [some("3.0.0"), some("1.0.0"), None]
    );
}

/// Going back from it doesn't either, but from one that is only not to be read
/// just now it does.
#[tokio::test]
async fn going_back_from_a_damaged_agent_leaves_nothing_to_go_back_to() {
    let desk = Desk::new();
    let worker = desk.worker().await;
    install(&worker).await;
    at(&worker, Step::Done).await;
    see(&worker).await;
    update(&desk, &worker, "2.0.0").await;
    see(&worker).await;
    let program = PathBuf::from(worker.entry("reg-made-up").await.unwrap().command);
    let folder = program.parent().unwrap().to_path_buf();
    let may = |path: &PathBuf, mode: u32| {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    };

    // Root reads it all the same, and then there is nothing to try.
    let usual = std::fs::metadata(&folder).unwrap().permissions().mode();
    may(&folder, 0o000);
    if std::fs::read_dir(&folder).is_err() {
        assert!(!worker.registry_installed().await.unwrap().agents[0].changed);
        go_back(&worker).await;
        assert_eq!(
            versions(&worker).await,
            [some("1.0.0"), some("2.0.0"), None]
        );
        go_back(&worker).await;
    }
    may(&folder, usual);

    may(&program, 0o700);
    std::fs::write(&program, "#!/bin/sh\necho made up\n").unwrap();
    // The same answer from the look that is remembered.
    for _ in 0..2 {
        assert!(worker.registry_installed().await.unwrap().agents[0].changed);
    }
    go_back(&worker).await;
    assert_eq!(versions(&worker).await, [some("1.0.0"), None, None]);
    assert!(!worker.registry_installed().await.unwrap().agents[0].changed);
}

/// An update leaves one of the two versions before it behind. While nobody can
/// tell which is the good one, it waits.
#[tokio::test]
async fn an_update_waits_while_the_files_before_it_cannot_be_read() {
    let desk = Desk::new();
    let worker = desk.worker().await;
    install(&worker).await;
    at(&worker, Step::Done).await;
    see(&worker).await;
    update(&desk, &worker, "2.0.0").await;
    see(&worker).await;
    update(&desk, &worker, "3.0.0").await;
    let program = PathBuf::from(worker.entry("reg-made-up").await.unwrap().command);
    let folder = program.parent().unwrap();
    let usual = std::fs::metadata(folder).unwrap().permissions();
    std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o000)).unwrap();
    // Root reads it all the same, and then there is nothing to try.
    if std::fs::read_dir(folder).is_err() {
        let agents = worker.registry_installed().await.unwrap().agents;
        let new = agents[0].new.as_ref().unwrap().fingerprint.clone();
        let seen = json!({"id": "made-up", "fingerprint": new});
        let refused = worker.registry_seen(request(seen)).await.unwrap_err();
        assert!(refused.contains("nothing was changed"), "{refused}");
        assert_eq!(
            versions(&worker).await,
            [some("2.0.0"), some("1.0.0"), some("3.0.0")]
        );
    }
    std::fs::set_permissions(folder, usual).unwrap();
    see(&worker).await;
    assert_eq!(
        versions(&worker).await,
        [some("3.0.0"), some("2.0.0"), None]
    );
}

/// "Install it again" is what iii says of files it can't read. It leaves the
/// version before alone, so there is nothing to wait for.
#[tokio::test]
async fn a_repair_does_not_wait_for_files_that_cannot_be_read() {
    let desk = Desk::new();
    let worker = desk.worker().await;
    install(&worker).await;
    at(&worker, Step::Done).await;
    see(&worker).await;
    update(&desk, &worker, "2.0.0").await;
    see(&worker).await;
    let program = PathBuf::from(worker.entry("reg-made-up").await.unwrap().command);
    let folder = program.parent().unwrap();
    std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o000)).unwrap();
    install(&worker).await;
    at(&worker, Step::Done).await;
    see(&worker).await;
    assert_eq!(
        versions(&worker).await,
        [some("2.0.0"), some("1.0.0"), None]
    );
}

/// A write the state worker took and then could not keep.
#[tokio::test]
async fn a_record_that_cannot_be_stored_is_what_it_was_after_a_restart() {
    let desk = Desk::new();
    let worker = desk.worker().await;
    install(&worker).await;
    at(&worker, Step::Done).await;
    see(&worker).await;

    // The first write names no value it expects, and changes nothing.
    desk.host.fail_flush_after(1);
    remove(&worker).await.unwrap_err();
    assert!(desk.offered());
    let worker = desk.restart(worker).await;
    assert_eq!(versions(&worker).await, [some("1.0.0"), None, None]);
    assert_eq!(desk.folders().len(), 1);

    desk.releases("2.0.0");
    // The first write names no value it expects, and changes nothing.
    desk.host.fail_flush_after(1);
    install(&worker).await;
    at(&worker, Step::Failed).await;
    let worker = desk.restart(worker).await;
    assert_eq!(versions(&worker).await, [some("1.0.0"), None, None]);
    assert!(worker.entry("reg-made-up").await.is_some());
}

/// Finder leaves a file in a folder somebody opened.
#[tokio::test]
async fn a_file_beside_the_versions_does_not_keep_them() {
    let desk = Desk::new();
    let worker = desk.worker().await;
    install(&worker).await;
    at(&worker, Step::Done).await;
    std::fs::write(desk.data.path().join("made-up/.DS_Store"), "x").unwrap();
    remove(&worker).await.unwrap();
    assert!(!desk.data.path().join("made-up").exists());
}

/// Sends "hi" in chat `s1`, and waits for the end of the turn.
async fn turn(desk: &Desk, turn: &str) {
    let folder = desk.data.path().display().to_string();
    let payload = json!({
        "session_id": "s1", "turn_id": turn, "harness": "acp-reg-made-up", "cwd": folder,
        "message": {"role": "user", "content": [{"type": "text", "text": "hi"}], "timestamp": 0},
        "user_entry_id": format!("e_{turn}_user"),
    });
    let id = "acp-reg-made-up::harness::turn";
    desk.host.invoke(id, payload).await.unwrap();
    eventually(&format!("turn {turn} ended"), || async {
        let reports = desk.host.reports("s1");
        let ended = |r: &Value| r["turn_id"] == turn && r["kind"] == "completed";
        reports.iter().any(ended)
    })
    .await;
}

// Prevents: an agent from the public list that nobody has seen ask, in a chat
// on Manual that says nothing about it.
#[tokio::test]
async fn a_chat_with_an_installed_agent_says_once_that_it_was_not_checked() {
    let desk = Desk::new();
    let worker = desk.worker().await;
    install(&worker).await;
    at(&worker, Step::Done).await;
    see(&worker).await;
    let manual = json!({"settings": {"mode": "manual"}, "source": "stored"});
    desk.host.answer("approval::get-settings", manual);
    for one in ["t1", "t2"] {
        turn(&desk, one).await;
    }
    let mut reports = desk.host.reports("s1").into_iter();
    assert!(reports.any(|r| r["turn_id"] == "t2" && r["status"] == "completed"));
    let entries = desk.host.transcript("s1").into_iter();
    let told: Vec<Value> = entries
        .map(|entry| entry["custom"]["data"].clone())
        .filter(|data| data["reason"] == "asking_unchecked")
        .collect();
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].to_string().contains("hasn't been checked"));
}

// Prevents: a pi installed from the public list that asks nobody in a chat on
// Manual, for its adapter starts through a script of another name.
#[tokio::test]
async fn pi_installed_from_npm_asks_like_the_one_found() {
    let desk = Desk::new();
    *desk.publisher.package.lock().unwrap() = "pi-acp";
    desk.comes_from_npm();
    let worker = desk.worker().await;
    install(&worker).await;
    at(&worker, Step::Done).await;
    see(&worker).await;
    for (mode, one) in [("manual", "t1"), ("full", "t2")] {
        let mode = json!({"settings": {"mode": mode}, "source": "stored"});
        desk.host.answer("approval::get-settings", mode);
        turn(&desk, one).await;
    }
    let envs = desk.agent.envs().into_iter();
    let chats = envs.filter(|env| env["III_SESSION_ID"] == "s1");
    let asks: Vec<bool> = chats.map(|env| env["III_PI_ASKS"].is_string()).collect();
    assert_eq!(asks, [true, false]);
}

/// Where it shows first is a chat, and the settings know it from then on.
#[tokio::test]
async fn a_message_to_a_changed_agent_is_seen_in_the_settings_too() {
    let desk = Desk::new();
    let worker = desk.worker().await;
    install(&worker).await;
    at(&worker, Step::Done).await;
    see(&worker).await;
    let described = || async { desk.host.invoke(HARNESS, json!({})).await.unwrap() };
    let ready = || async { described().await["state"] == "ready" };
    eventually("it is ready", ready).await;

    let program = desk.folders()[0].join("made-up");
    let open = std::fs::Permissions::from_mode(0o700);
    std::fs::set_permissions(&program, open).unwrap();
    std::fs::write(&program, "#!/bin/sh\necho made up\n").unwrap();
    turn(&desk, "t1").await;
    let now = described().await;
    assert_ne!(now["state"], "ready", "{now}");
    assert!(now.to_string().contains("Install it again"), "{now}");
    let changed = || async { worker.registry_installed().await.unwrap().agents[0].changed };
    assert!(changed().await);

    // Installed again, it is ready again.
    install(&worker).await;
    at(&worker, Step::Done).await;
    see(&worker).await;
    eventually("it is ready again", ready).await;
    assert!(!changed().await);
}

/// Who said yes, and to what: as iii tells it, of both calls.
#[tokio::test]
async fn a_version_keeps_who_said_yes_to_it() {
    let desk = Desk::new();
    let worker = desk.worker().await;
    let by = |name: &str, id: &str| InvocationCtx {
        function_id: "acp-client::registry::install".into(),
        invocation_id: "i-1".into(),
        caller: Some(Caller {
            worker_id: Some(id.into()),
            worker_name: Some(name.into()),
            ..Caller::default()
        }),
        activation: None,
        observe_depth: 0,
        metadata: None,
        traceparent: None,
        baggage: None,
    };
    scope(by("ade", "c-1"), install(&worker)).await;
    at(&worker, Step::Done).await;
    scope(by("script", "c-2"), see(&worker)).await;
    // The record, not what this worker still knows.
    let worker = desk.restart(worker).await;
    let agents = worker.registry_installed().await.unwrap().agents;
    let now = agents[0].now.as_ref().unwrap();
    let said = |yes: &Option<Yes>| {
        let yes = yes.clone().unwrap();
        assert!(yes.at_ms > 0);
        (yes.worker.unwrap(), yes.connection.unwrap())
    };
    assert_eq!(said(&now.agreed), ("ade".into(), "c-1".into()));
    assert_eq!(said(&now.taken), ("script".into(), "c-2".into()));
}

/// So that nobody has to ask again and again.
#[tokio::test]
async fn each_step_of_an_install_is_told() {
    let mut desk = Desk::new();
    desk.signer = Some(Arc::new(|_| Box::pin(async { Ok(None) })));
    let worker = desk.worker().await;
    install(&worker).await;
    at(&worker, Step::Unsigned).await;
    let steps = || {
        let calls = desk.host.calls().into_iter();
        let told = calls.filter(|(id, _)| id == "acp-client::registry::on-changed");
        told.map(|(_, now)| now["step"].clone())
            .collect::<Vec<Value>>()
    };
    eventually("it waits for the person", || async {
        steps().last() == Some(&json!("unsigned"))
    })
    .await;
    let yes = json!({"id": "made-up", "fingerprint": fingerprint(&worker).await, "start": true});
    worker.registry_answer(request(yes)).unwrap();
    at(&worker, Step::Done).await;
    eventually("it is done", || async {
        steps().last() == Some(&json!("done"))
    })
    .await;
    assert!(steps().contains(&json!("starting")));
    // Each once.
    let mut once = steps();
    once.dedup();
    assert_eq!(once, steps());
}

/// An open chat takes the new version, or the one gone back to, with its next
/// message, and goes on in its agent session.
#[tokio::test]
async fn an_open_chat_changes_the_version_and_keeps_its_session() {
    let desk = Desk::new();
    let loads = json!({"protocolVersion": 1, "agentCapabilities": {"loadSession": true}});
    desk.agent
        .rewrite(json!({"answers": {"initialize": {"result": loads}}}));
    let worker = desk.worker().await;
    install(&worker).await;
    at(&worker, Step::Done).await;
    see(&worker).await;
    turn(&desk, "t1").await;
    turn(&desk, "t2").await;
    let asked = |method: &str| {
        let log = desk.agent.log().into_iter();
        log.filter(|f| f["method"] == method).count()
    };
    assert_eq!(asked("session/load"), 0);

    // Installed and not seen: the chat stays on the old one.
    update(&desk, &worker, "2.0.0").await;
    turn(&desk, "t3").await;
    assert_eq!(asked("session/load"), 0);
    see(&worker).await;
    turn(&desk, "t4").await;
    assert_eq!(asked("session/load"), 1);
    go_back(&worker).await;
    turn(&desk, "t5").await;
    assert_eq!(asked("session/load"), 2);
    assert_eq!(asked("session/prompt"), 5);
}

const STORE: &str = "acp-client::state::compare-and-set";
const RECORD: &str = "acp_client_installed";

/// An id is somebody's word: it never leads out of the agents' folder, nor to
/// all of them.
#[tokio::test]
async fn removing_what_is_no_agent_removes_nothing() {
    let desk = Desk::new();
    let worker = desk.worker().await;
    install(&worker).await;
    at(&worker, Step::Done).await;
    see(&worker).await;
    let theirs = tempfile::tempdir().unwrap();
    std::fs::write(theirs.path().join("letter"), "x").unwrap();
    std::os::unix::fs::symlink(theirs.path(), desk.data.path().join("linked")).unwrap();
    let version = desk.folders()[0].clone();
    let version = version.file_name().unwrap().to_str().unwrap();
    let ids = [
        theirs.path().display().to_string(),
        String::new(),
        ".".into(),
        "..".into(),
        "Made-Up".into(),
        format!("made-up/{version}"),
        "../made-up".into(),
        "linked".into(),
    ];
    for id in ids {
        let agent = request(json!({"id": id}));
        worker.registry_remove(agent).await.unwrap_err();
        assert!(theirs.path().join("letter").exists(), "{id}");
        assert!(desk.folders()[0].join("made-up").exists(), "{id}");
    }
    assert!(desk.offered());
}

/// What an install left that the worker did not live to end.
#[tokio::test]
async fn removing_an_agent_takes_what_a_crash_left() {
    let desk = Desk::new();
    let worker = desk.worker().await;
    let left = desk.data.path().join("made-up/.new-0/files");
    std::fs::create_dir_all(&left).unwrap();
    std::fs::write(left.join("made-up"), "x").unwrap();
    remove(&worker).await.unwrap_err();
    assert!(!desk.data.path().join("made-up").exists());
}

/// The state took a version, and neither said so nor gave it back. Whatever
/// fails after that, its files stay.
#[tokio::test]
async fn the_files_of_a_version_the_state_may_name_stay() {
    let desk = Desk::new();
    let worker = desk.worker().await;
    install(&worker).await;
    at(&worker, Step::Done).await;
    see(&worker).await;
    desk.releases("2.0.0");
    desk.host.fail_flush_after(1);
    desk.host.fail_state_after(STORE, RECORD, 2, 3);
    install(&worker).await;
    at(&worker, Step::Failed).await;
    assert_eq!(desk.folders().len(), 2);
    desk.host.fail_state(STORE, RECORD, None, 1);
    remove(&worker).await.unwrap_err();
    assert_eq!(desk.folders().len(), 2);
    // The next write that succeeds settles it.
    remove(&worker).await.unwrap();
    assert!(desk.folders().is_empty());
}

#[tokio::test]
async fn a_record_that_cannot_be_read_is_tried_again() {
    let desk = Desk::new();
    let worker = desk.worker().await;
    install(&worker).await;
    at(&worker, Step::Done).await;
    see(&worker).await;
    worker.shutdown().await;
    desk.host
        .fail_state("acp-client::state::get", RECORD, None, 2);
    let _worker = desk.worker().await;
    assert!(!desk.offered());
    eventually("it is offered", || async { desk.offered() }).await;
}

/// Between the look at who signed it and its first start.
#[tokio::test]
async fn a_program_changed_before_it_is_put_in_place_is_refused() {
    let mut desk = Desk::new();
    desk.signer = Some(Arc::new(|program: PathBuf| {
        Box::pin(async move {
            let open = std::fs::Permissions::from_mode(0o700);
            std::fs::set_permissions(&program, open).unwrap();
            std::fs::write(&program, "#!/bin/sh\necho made up\n").unwrap();
            Ok(Some(Signed {
                name: "Example Inc.".into(),
                team: None,
            }))
        })
    }));
    let worker = desk.worker().await;
    install(&worker).await;
    let failed = at(&worker, Step::Failed).await.problem.unwrap();
    assert!(
        failed.contains("changed after it was downloaded"),
        "{failed}"
    );
    assert!(desk.folders().is_empty());
}

#[tokio::test]
async fn a_program_that_changes_its_own_files_is_not_installed() {
    let desk = Desk::new();
    {
        let mut now = desk.publisher.now.lock().unwrap();
        let body = String::from_utf8(now.1.clone()).unwrap();
        let more = "#!/bin/sh\nchmod u+w \"$0\"; echo '# more' >> \"$0\"\n";
        now.1 = body.replacen("#!/bin/sh\n", more, 1).into_bytes();
    }
    let worker = desk.worker().await;
    install(&worker).await;
    let failed = at(&worker, Step::Failed).await.problem.unwrap();
    assert!(failed.contains("changed its own files"), "{failed}");
    assert_eq!(versions(&worker).await, [None, None, None]);
}

/// A yes that comes while the worker stops starts nothing.
#[tokio::test]
async fn nothing_starts_once_the_worker_stops() {
    let mut desk = Desk::new();
    desk.signer = Some(Arc::new(|_| Box::pin(async { Ok(None) })));
    let worker = desk.worker().await;
    install(&worker).await;
    let fingerprint = at(&worker, Step::Unsigned).await.fingerprint;
    worker.shutdown().await;
    let yes = json!({"id": "made-up", "fingerprint": fingerprint, "start": true});
    worker.registry_answer(request(yes)).unwrap();
    at(&worker, Step::Failed).await;
    assert_eq!(desk.agent.log().len(), 0);
    assert!(desk.folders().is_empty());
}

#[tokio::test]
async fn removing_an_agent_ends_its_install() {
    for (hangs, step) in [(true, Step::Downloading), (false, Step::Unsigned)] {
        let mut desk = Desk::new();
        desk.signer = Some(Arc::new(|_| Box::pin(async { Ok(None) })));
        desk.publisher.hangs.store(hangs, Ordering::SeqCst);
        let worker = desk.worker().await;
        install(&worker).await;
        at(&worker, step).await;
        eventually("some of it is here", || async {
            standing(&worker).bytes > 0
        })
        .await;
        remove(&worker).await.unwrap();
        let ended = standing(&worker);
        assert_eq!(ended.step, Step::Failed);
        assert_eq!(ended.problem.as_deref(), Some("The install was stopped."));
        assert!(ended.stopped);
        assert_eq!(versions(&worker).await, [None, None, None]);
        assert!(desk.folders().is_empty(), "{:?}", desk.folders());

        // The next one is a new one, and only that one starts.
        desk.publisher.hangs.store(false, Ordering::SeqCst);
        install(&worker).await;
        let fingerprint = at(&worker, Step::Unsigned).await.fingerprint;
        assert_eq!(desk.agent.log().len(), 0);
        let yes = json!({"id": "made-up", "fingerprint": fingerprint, "start": true});
        worker.registry_answer(request(yes)).unwrap();
        at(&worker, Step::Done).await;
    }
}

/// The look at who signed a program can take minutes.
#[tokio::test]
async fn an_install_can_be_stopped_while_its_signature_is_checked() {
    let mut desk = Desk::new();
    desk.signer = Some(Arc::new(|_| Box::pin(std::future::pending())));
    let worker = desk.worker().await;
    install(&worker).await;
    at(&worker, Step::Checking).await;
    let removed = tokio::time::timeout(Duration::from_secs(10), remove(&worker)).await;
    removed.expect("it doesn't wait for the check").unwrap();
    at(&worker, Step::Failed).await;
    assert!(desk.folders().is_empty());
}

#[tokio::test]
async fn an_update_that_is_stopped_leaves_what_was_there() {
    let desk = Desk::new();
    let worker = desk.worker().await;
    install(&worker).await;
    at(&worker, Step::Done).await;
    see(&worker).await;
    desk.releases("2.0.0");
    desk.publisher.hangs.store(true, Ordering::SeqCst);
    install(&worker).await;
    let fingerprint = at(&worker, Step::Downloading).await.fingerprint;
    let stop =
        |of: &str| worker.registry_stop(request(json!({"id": "made-up", "fingerprint": of})));
    stop("another").await.unwrap_err();
    assert_eq!(stop(&fingerprint).await.unwrap().step, Step::Failed);
    assert_eq!(versions(&worker).await, [some("1.0.0"), None, None]);
    assert_eq!(desk.folders().len(), 1);
    assert!(desk.offered());
}

/// A turn that still runs on the old version, or its open chat.
#[tokio::test]
async fn what_the_old_version_says_is_not_taken_for_the_new_one_s() {
    let desk = Desk::new();
    let worker = desk.worker().await;
    install(&worker).await;
    at(&worker, Step::Done).await;
    see(&worker).await;
    let of_now = || async {
        let entry = worker.entry("reg-made-up").await.unwrap();
        Origin::of(&entry, worker.sign_in_count("reg-made-up"))
    };
    let old = of_now().await;
    update(&desk, &worker, "2.0.0").await;
    see(&worker).await;
    worker.probe("reg-made-up").await.unwrap();
    let new = of_now().await;
    for (from, expected) in [(old, ProbeStatus::Ready), (new, ProbeStatus::SignIn)] {
        worker
            .update_cache(&from, |cache| cache.status = ProbeStatus::SignIn)
            .await;
        let cache = worker.cache("reg-made-up").await.unwrap();
        assert_eq!(cache.status, expected);
    }
}

#[tokio::test]
async fn an_agent_from_npm_is_installed_as_its_page_showed_it() {
    let mut desk = Desk::new();
    desk.comes_from_npm();
    // Nobody signs a script: its page says so, and no second yes is asked.
    desk.signer = Some(Arc::new(|_| Box::pin(async { Ok(None) })));
    let worker = desk.worker().await;
    let page = worker.registry_show(request(json!({"id": "made-up"})));
    let page = page.await.unwrap();
    assert_eq!(page.refusal, None);
    let has = |words: &str| page.notes.iter().any(|note| note.contains(words));
    assert!(has("can't tell who made these packages") && has("One of its packages wants"));
    let program = page.program.as_ref().unwrap();
    assert_eq!(program.command, ["node_modules/made-up/agent"]);
    assert_eq!(program.npm.as_ref().unwrap().packages, 2);

    // npm has a newer package by now. What the person read counts.
    desk.npm_has("1.0.1");
    let yes = json!({"id": "made-up", "fingerprint": page.fingerprint});
    worker.registry_install(request(yes.clone())).await.unwrap();
    at(&worker, Step::Done).await;
    see(&worker).await;
    assert!(desk.offered());
    let lock = desk.folders()[0].join("package-lock.json");
    let lock = std::fs::read_to_string(lock).unwrap();
    assert!(lock.contains("needed-1.0.0.tgz"), "{lock}");

    // A worker that doesn't know that page any more asks npm again.
    let worker = desk.restart(worker).await;
    let refused = worker.registry_install(request(yes)).await.unwrap_err();
    assert!(refused.contains("changed since you looked"), "{refused}");
    // The other list is another version to go back from.
    install(&worker).await;
    at(&worker, Step::Done).await;
    see(&worker).await;
    assert_eq!(
        versions(&worker).await,
        [some("1.0.0"), some("1.0.0"), None]
    );
}

#[tokio::test]
async fn an_agent_from_npm_that_was_changed_does_not_start() {
    let desk = Desk::new();
    desk.comes_from_npm();
    let worker = desk.worker().await;
    install(&worker).await;
    at(&worker, Step::Done).await;
    see(&worker).await;
    // It was tried when it was installed, and is probed once it was seen. This
    // probe comes after that one, so none runs on beside the change below.
    eventually("it is probed", || async { desk.agent.cwds().len() == 2 }).await;
    worker.probe("reg-made-up").await.unwrap();
    let program = desk.folders()[0].join("node_modules/made-up/agent");
    let open = std::fs::Permissions::from_mode(0o700);
    std::fs::set_permissions(&program, open).unwrap();
    let mut body = std::fs::read(&program).unwrap();
    body.extend(b"# changed\n");
    std::fs::write(&program, body).unwrap();
    let row = worker.probe("reg-made-up").await.unwrap();
    assert!(row.detail.unwrap().contains("Install it again"));
    assert_eq!(desk.agent.cwds().len(), 3, "it started once more");
}

#[tokio::test]
async fn an_agent_of_iii_s_own_loads_the_library_a_person_said_yes_to() {
    let mut desk = Desk::new();
    desk.is_iii_s_own("v22.13.0");
    // Asked about a program only: a library has none.
    desk.signer = Some(Arc::new(|_| Box::pin(async { Err("asked".into()) })));
    let worker = desk.worker().await;
    let page = worker.registry_show(request(json!({"id": "made-up"})));
    let page = page.await.unwrap();
    assert_eq!((page.refusal, page.name), (None, "Made Up of iii".into()));
    let has = |words: &str| page.notes.iter().any(|note| note.contains(words));
    assert!(has("It is a library") && has("It has a bill of its own."));
    let program = page.program.unwrap();
    assert!(program.command.is_empty() && program.env.is_empty());
    assert_eq!(program.npm.unwrap().package, "made-up@1.0.0");

    install(&worker).await;
    at(&worker, Step::Done).await;
    see(&worker).await;
    assert!(desk.offered());
    eventually("it is probed", || async { desk.agent.cwds().len() == 2 }).await;
    let folder = desk.folders()[0].clone();
    let env = desk.agent.envs().pop().unwrap();
    assert_eq!(env["III_MADE_UP"], json!(folder.display().to_string()));

    let kept = env["III_MADE_UP_KEEPS"].as_str().unwrap();
    assert!(kept.ends_with("/.kept/made-up"), "{kept}");
    // Only the version this iii was made for is of use, so none comes by itself.
    let wish = json!({"id": "made-up", "fingerprint": page.fingerprint, "enabled": true});
    let refused = worker.registry_updates(request(wish)).await.unwrap_err();
    assert!(refused.contains("doesn't update by itself"), "{refused}");

    // What starts is what this worker brought, whatever lies in its place.
    let adapters = std::fs::read_dir(desk.data.path().join(".adapters"));
    let adapters: Vec<PathBuf> = adapters.unwrap().map(|e| e.unwrap().path()).collect();
    let [adapter] = &adapters[..] else {
        panic!("{adapters:?}");
    };
    std::fs::write(adapter, "// another\n").unwrap();
    worker.probe("reg-made-up").await.unwrap();
    let ran = std::fs::read_to_string(desk.npm.path().join("ran")).unwrap();
    assert_eq!(ran, "// iii's own program\n");
    let started = desk.agent.cwds().len();

    // The library is held to what was installed, like any agent's files.
    let library = folder.join("node_modules/made-up/agent");
    let open = std::fs::Permissions::from_mode(0o700);
    std::fs::set_permissions(&library, open).unwrap();
    std::fs::write(&library, "changed").unwrap();
    let row = worker.probe("reg-made-up").await.unwrap();
    assert!(row.detail.unwrap().contains("Install it again"));
    assert_eq!(desk.agent.cwds().len(), started);
}

#[tokio::test]
async fn an_agent_of_iii_s_own_asks_for_its_node_before_the_yes() {
    let mut desk = Desk::new();
    desk.is_iii_s_own("v20.11.1");
    let worker = desk.worker().await;
    let page = worker.registry_show(request(json!({"id": "made-up"})));
    let refusal = page.await.unwrap().refusal.unwrap();
    assert_eq!(
        refusal,
        "Made Up of iii needs Node.js 22.13 or newer. This computer has 20.11."
    );
    let yes = json!({"id": "made-up", "fingerprint": fingerprint(&worker).await});
    assert_eq!(
        worker.registry_install(request(yes)).await.unwrap_err(),
        refusal
    );
}

#[tokio::test]
async fn a_library_nobody_loads_any_more_is_no_agent() {
    let mut desk = Desk::new();
    desk.is_iii_s_own("v22.13.0");
    let worker = desk.worker().await;
    install(&worker).await;
    at(&worker, Step::Done).await;
    see(&worker).await;
    desk.own = &[];
    let worker = desk.restart(worker).await;
    assert!(!desk.offered());
    // It can still be taken away.
    remove(&worker).await.unwrap();
    assert!(desk.folders().is_empty());
}

#[tokio::test]
async fn a_later_iii_starts_only_the_library_it_was_made_for() {
    let mut desk = Desk::new();
    desk.is_iii_s_own("v22.13.0");
    let worker = desk.worker().await;
    install(&worker).await;
    at(&worker, Step::Done).await;
    see(&worker).await;
    eventually("it is probed", || async { desk.agent.cwds().len() == 2 }).await;
    worker.probe("reg-made-up").await.unwrap();
    let started = desk.agent.cwds().len();

    desk.own = LATER;
    let worker = desk.restart(worker).await;
    let row = worker.probe("reg-made-up").await.unwrap();
    let why = row.detail.unwrap();
    assert!(
        why.contains("needs made-up@1.1.0 now, and made-up@1.0.0 is installed"),
        "{why}"
    );
    assert!(why.ends_with("Install it again to go on."), "{why}");
    assert_eq!(desk.agent.cwds().len(), started);
    let agents = worker.registry_installed().await.unwrap().agents;
    assert_eq!(agents[0].listed, some("1.1.0"));

    let lock = desk.npm.path().join("lock");
    let later = std::fs::read_to_string(&lock).unwrap();
    std::fs::write(&lock, later.replace("1.0.0", "1.1.0")).unwrap();
    install(&worker).await;
    at(&worker, Step::Done).await;
    see(&worker).await;
    // The one before is there, but no version to go back to.
    assert_eq!(versions(&worker).await, [some("1.1.0"), None, None]);
    let row = worker.probe("reg-made-up").await.unwrap();
    assert_eq!(row.detail, None);
}

#[tokio::test]
async fn an_agent_of_iii_s_own_that_cannot_ask_runs_only_on_full() {
    let mut desk = Desk::new();
    desk.is_iii_s_own("v22.13.0");
    let on = |chat: &str| {
        let settings = json!({"settings": {"mode": chat}, "source": "stored"});
        desk.host.answer("approval::get-settings", settings);
    };
    on("manual");
    let worker = desk.worker().await;
    install(&worker).await;
    at(&worker, Step::Done).await;
    see(&worker).await;
    eventually("it is probed", || async { desk.agent.cwds().len() == 2 }).await;
    worker.probe("reg-made-up").await.unwrap();
    let completed = |turn: &str| {
        let reports = desk.host.reports("s1").into_iter();
        let mut ends = reports.filter(|r| r["turn_id"] == turn && r["kind"] == "completed");
        ends.next().unwrap()
    };
    let probed = desk.agent.cwds().len();
    for (chat, id) in [("manual", "t1"), ("auto", "t2")] {
        on(chat);
        turn(&desk, id).await;
        let end = completed(id);
        assert_eq!(end["status"], "failed", "{end}");
        let why = end["reason"].to_string();
        assert!(why.contains("only in chats on Full"), "{end}");
    }
    assert_eq!(desk.agent.cwds().len(), probed, "nothing was started");

    on("full");
    turn(&desk, "t3").await;
    assert_eq!(completed("t3")["status"], "completed");
    // Its adapter is told too, and that a probe is none.
    let log = desk.agent.log();
    let opened: Vec<&Value> = (log.iter())
        .filter(|frame| frame["method"] == "session/new")
        .collect();
    assert_eq!(opened.len(), probed + 1);
    let (chat, probes) = opened.split_last().unwrap();
    assert_eq!(chat["params"]["_meta"], json!({"iii": {"mode": "full"}}));
    for frame in probes {
        assert_eq!(frame["params"]["_meta"], json!({"iii": {"probe": true}}));
    }
    // Put on Manual after the turn began, and before the message is out.
    let read = std::sync::atomic::AtomicBool::new(false);
    desk.host.answer_with("approval::get-settings", move |_| {
        let mode = match read.swap(true, Ordering::SeqCst) {
            false => "full",
            true => "manual",
        };
        Ok(json!({"settings": {"mode": mode}, "source": "stored"}))
    });
    turn(&desk, "t4").await;
    let end = completed("t4");
    assert_eq!(end["status"], "failed", "{end}");
    let why = end["reason"].to_string();
    assert!(
        why.contains("didn't get the message") && why.contains("runs only in chats on Full"),
        "{end}"
    );
    turn(&desk, "t5").await;
    assert_eq!(completed("t5")["status"], "failed");
    assert_eq!(desk.agent.cwds().len(), probed + 1);
}
