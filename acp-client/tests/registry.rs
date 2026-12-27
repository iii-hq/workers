//! The public list of ACP agents, as a person looks through it: with a
//! made-up registry and a made-up publisher, and no network.

mod support;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use acp_client::agent_path::PathSources;
use acp_client::manager::{Manager, ManagerOptions};
use acp_client::registry::fetch::{Fetch, Seen};
use acp_client::registry::page::Page;
use acp_client::registry::shelf::{List, ListRequest, Place, ShowRequest};
use serde_json::{Value, json};
use support::FakeHost;

const SUM: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const PLATFORMS: [&str; 8] = [
    "darwin-aarch64",
    "darwin-x86_64",
    "linux-aarch64",
    "linux-aarch64-musl",
    "linux-x86_64",
    "linux-x86_64-musl",
    "windows-aarch64",
    "windows-x86_64",
];

/// Answers with what the test put there, and counts.
struct Fake {
    list: Mutex<Result<Value, String>>,
    seen: Mutex<Result<Seen, String>>,
    lists: AtomicUsize,
    looks: Mutex<Vec<String>>,
}

#[async_trait::async_trait]
impl Fetch for Fake {
    async fn get(&self, _: &str, _: usize) -> Result<Vec<u8>, String> {
        self.lists.fetch_add(1, Ordering::SeqCst);
        let list = self.list.lock().unwrap().clone();
        list.map(|agents| json!({"agents": agents}).to_string().into_bytes())
    }

    async fn look(&self, address: &str) -> Result<Seen, String> {
        self.looks.lock().unwrap().push(address.to_string());
        self.seen.lock().unwrap().clone()
    }

    async fn save(
        &self,
        _: &str,
        _: u64,
        _: tokio::sync::mpsc::Sender<Vec<u8>>,
        _: &(dyn Fn(u64) + Send + Sync),
    ) -> Result<Seen, String> {
        unreachable!("looking downloads nothing")
    }
}

fn agent(id: &str, sum: Option<&str>) -> Value {
    let mut file = json!({
        "archive": format!("https://example.com/{id}.tar.gz"),
        "cmd": format!("./{id}"),
        "args": ["acp"],
        "env": {"MADE_UP": "1"},
    });
    if let Some(sum) = sum {
        file["sha256"] = json!(sum);
    }
    let files = PLATFORMS.map(|platform| (platform.to_string(), file.clone()));
    let files: serde_json::Map<String, Value> = files.into_iter().collect();
    json!({"id": id, "name": id, "version": "1.2.3", "distribution": {"binary": files}})
}

struct Desk {
    fake: Arc<Fake>,
    folder: tempfile::TempDir,
}

impl Desk {
    fn new(agents: Value) -> Self {
        let fake = Fake {
            list: Mutex::new(Ok(agents)),
            seen: Mutex::new(Ok(Seen {
                address: "https://files.example.com/a.tar.gz?signature=1".into(),
                size: Some(1_000),
            })),
            lists: AtomicUsize::new(0),
            looks: Mutex::default(),
        };
        Self {
            fake: Arc::new(fake),
            folder: tempfile::tempdir().unwrap(),
        }
    }

    /// A worker just started on this folder.
    fn worker(&self) -> Arc<Manager> {
        let registry = Place {
            fetch: Some(self.fake.clone()),
            folder: Some(self.folder.path().to_path_buf()),
            own: &[],
            signer: None,
            fresh: None,
            retry: None,
        };
        // No npm of the computer the test runs on.
        let paths = PathSources {
            worker: Some("/nowhere".into()),
            ..PathSources::default()
        };
        let options = ManagerOptions {
            registry,
            paths,
            ..ManagerOptions::default()
        };
        Manager::new(FakeHost::new(), options)
    }

    fn sees(&self, seen: Result<Seen, String>) {
        *self.fake.seen.lock().unwrap() = seen;
    }

    fn lists(&self) -> usize {
        self.fake.lists.load(Ordering::SeqCst)
    }

    fn looks(&self) -> usize {
        self.fake.looks.lock().unwrap().len()
    }
}

async fn list(worker: &Manager, search: &str) -> Result<List, String> {
    let request = json!({"search": search});
    let request: ListRequest = serde_json::from_value(request).unwrap();
    worker.registry_list(request).await
}

async fn show(worker: &Manager, id: &str) -> Result<Page, String> {
    let request: ShowRequest = serde_json::from_value(json!({"id": id})).unwrap();
    worker.registry_show(request).await
}

#[tokio::test]
async fn looking_through_the_list_asks_no_publisher_and_the_registry_once() {
    let desk = Desk::new(json!([agent("one", Some(SUM)), agent("two", None)]));
    let worker = desk.worker();
    assert_eq!(desk.lists(), 0, "nothing is asked before a person looks");
    let all = list(&worker, "").await.unwrap();
    assert_eq!((all.agents.len(), all.more, all.problem), (2, 0, None));
    assert_eq!(all.agents[0].refusal, None);
    assert!(!all.agents[0].npm);
    let why = all.agents[1].refusal.as_deref().unwrap();
    assert!(why.contains("no checksum"), "{why}");
    assert_eq!(list(&worker, "tw").await.unwrap().agents[0].id, "two");
    assert_eq!((desk.lists(), desk.looks()), (1, 0));

    // A restart takes the list it kept.
    list(&desk.worker(), "").await.unwrap();
    assert_eq!(desk.lists(), 1);
}

#[tokio::test]
async fn without_the_registry_the_old_list_says_so() {
    let desk = Desk::new(json!([agent("one", Some(SUM))]));
    *desk.fake.list.lock().unwrap() = Err("It is away.".into());
    let worker = desk.worker();
    let none = list(&worker, "").await.unwrap_err();
    assert!(none.contains("It is away."), "{none}");
    // Not asked again right away.
    list(&worker, "").await.unwrap_err();
    assert_eq!(desk.lists(), 1);

    // A list from long ago.
    let text = json!({"agents": [agent("one", Some(SUM))]}).to_string();
    let kept = json!({"read_at_ms": 1_000, "list": text});
    std::fs::write(desk.folder.path().join("registry.json"), kept.to_string()).unwrap();
    let old = list(&desk.worker(), "").await.unwrap();
    assert_eq!((old.agents.len(), old.read_at_ms), (1, 1_000));
    assert_eq!(old.problem.as_deref(), Some("It is away."));

    // An empty list doesn't take its place.
    *desk.fake.list.lock().unwrap() = Ok(json!([]));
    let old = list(&desk.worker(), "").await.unwrap();
    assert!(old.agents.len() == 1 && old.problem.is_some());
}

#[tokio::test]
async fn the_page_shows_what_would_come_and_its_fingerprint_covers_it() {
    let desk = Desk::new(json!([agent("one", Some(SUM))]));
    let worker = desk.worker();
    let page = show(&worker, "one").await.unwrap();
    assert_eq!(page.refusal, None);
    assert!(page.notes[0].contains("whatever you can"));
    let program = page.program.as_ref().unwrap();
    assert_eq!(program.address, "https://example.com/one.tar.gz");
    // The signature of the last address is another one each time.
    let ends_at = program.ends_at.as_deref();
    assert_eq!(ends_at, Some("https://files.example.com/a.tar.gz"));
    assert_eq!(program.command, ["one", "acp"]);
    assert_eq!(program.env["MADE_UP"], "1");
    let folder = desk.folder.path().join("one").join("1.2.3-0123456789ab");
    assert_eq!(program.folder, folder.display().to_string());

    let seen = |address: &str, size| {
        Ok(Seen {
            address: address.into(),
            size: Some(size),
        })
    };
    desk.sees(seen(
        "https://files.example.com/a.tar.gz?signature=2",
        1_000,
    ));
    assert_eq!(show(&worker, "one").await.unwrap(), page);
    // Another place or another size is another page.
    for other in [
        seen("https://elsewhere.example.com/a.tar.gz", 1_000),
        seen("https://files.example.com/b.tar.gz", 1_000),
        seen("https://files.example.com/a.tar.gz", 1_001),
    ] {
        desk.sees(other);
        let now = show(&worker, "one").await.unwrap();
        assert_ne!(now.fingerprint, page.fingerprint);
    }
    // So is another command from the registry.
    desk.sees(seen("https://files.example.com/a.tar.gz", 1_000));
    let mut changed = agent("one", Some(SUM));
    for platform in PLATFORMS {
        changed["distribution"]["binary"][platform]["args"] = json!(["acp", "--more"]);
    }
    *desk.fake.list.lock().unwrap() = Ok(json!([changed]));
    std::fs::remove_file(desk.folder.path().join("registry.json")).unwrap();
    let now = show(&desk.worker(), "one").await.unwrap();
    assert_ne!(now.fingerprint, page.fingerprint);
}

#[tokio::test]
async fn a_download_nobody_can_check_gives_way_to_npm() {
    let mut both = agent("both", None);
    both["distribution"]["npx"] = json!({"package": "made-up@1.2.3"});
    let desk = Desk::new(json!([both]));
    let worker = desk.worker();
    let row = list(&worker, "").await.unwrap().agents.remove(0);
    assert_eq!((row.refusal, row.npm), (None, true));
    // This computer has no npm, which only its page asks for.
    let page = show(&worker, "both").await.unwrap();
    assert!(page.refusal.unwrap().contains("there is no npm"));
    assert_eq!((page.program, desk.looks()), (None, 0));
}

#[tokio::test]
async fn an_agent_that_cannot_be_installed_says_why_and_asks_nobody() {
    let npm = json!({"id": "npm", "name": "npm", "version": "1.2.3",
        "distribution": {"npx": {"package": "made-up@1.2.3"}}});
    let claude = json!({"id": "claude", "name": "Claude", "version": "1.2.3",
        "distribution": {"npx": {"package": "@agentclientprotocol/claude-agent-acp@1.2.3"}}});
    let codex = json!({"id": "codex-acp", "name": "Codex", "version": "1.2.3",
        "distribution": {"npx": {"package": "@agentclientprotocol/codex-acp@1.2.3"}}});
    let nowhere = json!({"id": "nowhere", "name": "nowhere", "version": "1.2.3",
        "distribution": {"binary": {}}});
    let desk = Desk::new(json!([
        agent("unchecked", None),
        npm,
        claude,
        codex,
        nowhere
    ]));
    let worker = desk.worker();
    for (id, why) in [
        ("unchecked", "no checksum"),
        ("npm", "there is no npm"),
        ("claude", "a harness of its own"),
        ("nowhere", "no version for this computer"),
    ] {
        let page = show(&worker, id).await.unwrap();
        let refusal = page.refusal.unwrap();
        assert!(refusal.contains(why), "{id}: {refusal}");
        assert!(page.notes.is_empty(), "{id}");
    }
    assert_eq!(desk.looks(), 0);
    assert!(show(&worker, "codex-acp").await.is_err());

    // The publisher is away: the page says so, and can't be said yes to.
    let desk = Desk::new(json!([agent("one", Some(SUM))]));
    desk.sees(Err("The server answered 404.".into()));
    let page = show(&desk.worker(), "one").await.unwrap();
    assert!(page.refusal.unwrap().contains("404"));
}

/// Under its own key, which is often another one than the registry's id.
#[tokio::test]
async fn an_agent_the_computer_has_is_marked() {
    let ids = ["qwen-code", "kimi", "kimi-code", "goose"];
    let agents: Vec<Value> = ids.iter().map(|id| agent(id, Some(SUM))).collect();
    let desk = Desk::new(json!(agents));
    let worker = desk.worker();
    let entry = json!({"command": "/nowhere/made-up"});
    let entries = json!({"qwen": entry, "kimi": entry, "reg-goose": entry});
    let entries = json!({"agents": entries, "auto_detect": false});
    let entries = acp_client::config::RawConfig::from_value(&entries);
    worker.apply_config(entries).await;
    let rows = list(&worker, "").await.unwrap().agents;
    let present = rows.iter().filter(|row| row.present);
    let mut present: Vec<&str> = present.map(|row| row.id.as_str()).collect();
    present.sort();
    assert_eq!(present, ["kimi-code", "qwen-code"]);
}
