//! A device's whole life, from being asked for to its end, against a stand-in
//! pool.

mod support;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use devices::leases::{Leases, Limits, Owner, Stage, Who};
use devices::models::{Model, Platform};
use devices::pool::Pool;
use devices::source::{Source, Token};
use serde_json::{Value, json};
use support::{Asked, StandIn};
use tokio::runtime::Runtime;

const MODEL: &str = "iPhone 17 Pro";
const LIMITS: Limits = Limits {
    at_once: 1,
    longest: Duration::from_secs(3_600),
};

/// What the pool does with a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Line {
    #[default]
    Queued,
    Granted,
    /// It makes the device: too late to call it off.
    Preparing,
    Cancelled,
    Failed(&'static str),
}

#[derive(Default)]
struct Pretend {
    line: Line,
    /// What the asker called the lease.
    name: String,
    /// Nothing gets through to it.
    down: bool,
    /// It ended the lease by itself.
    over: bool,
    /// It takes the next wish, and says so in a way nobody can read.
    mumbles: bool,
    released: Vec<String>,
}

type Shared = Arc<Mutex<Pretend>>;

fn answer(pretend: &Shared, asked: &Asked) -> (u16, String) {
    let line = asked.line.as_str();
    if line.starts_with("GET /v1/lease-requests/req_1") {
        // The real one answers when something changed.
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut now = pretend.lock().unwrap();
    if now.down {
        // As a proxy says it, of a pool behind it.
        return (502, "Bad Gateway".into());
    }
    let lease = json!({
        "id": now.name, "platform": "ios", "device": "iPhone 17 Pro", "os": "27.0",
        "udid": "6F1D", "ttlMs": 900_000
    });
    let request = |mut fields: Value| {
        fields["id"] = "req_1".into();
        json!({ "request": fields }).to_string()
    };
    if line == "POST /v1/lease-requests" {
        now.name = asked.body["leaseId"].as_str().unwrap().to_string();
        if std::mem::take(&mut now.mumbles) {
            return (201, "{}".into());
        }
        return (201, request(json!({ "state": "queued" })));
    }
    if line.starts_with("GET /v1/lease-requests/req_1") {
        let fields = match now.line {
            Line::Queued => json!({ "state": "queued", "queuePosition": 3 }),
            Line::Granted => json!({ "state": "granted", "lease": lease }),
            Line::Preparing => json!({ "state": "provisioning" }),
            Line::Cancelled => json!({ "state": "cancelled" }),
            Line::Failed(code) => {
                json!({ "state": "failed", "error": { "code": code, "message": "tok_9 has it" } })
            }
        };
        return (200, request(fields));
    }
    let error = |code: &str| json!({ "error": { "code": code, "message": "lse_1" } }).to_string();
    if line == "DELETE /v1/lease-requests/req_1" {
        if now.line != Line::Queued {
            return (409, error("REQUEST_NOT_CANCELLABLE"));
        }
        now.line = Line::Cancelled;
        return (204, String::new());
    }
    if line == "GET /v1/leases" {
        let ours = (now.line == Line::Granted && !now.over).then(|| json!({ "id": now.name }));
        let leases: Vec<Value> = ours
            .into_iter()
            .chain([json!({ "id": "lse_somebodys" })])
            .collect();
        return (200, json!({ "leases": leases }).to_string());
    }
    // Before it granted one, there is none to give back either.
    if now.over || now.line != Line::Granted {
        return (404, error("UNKNOWN_LEASE"));
    }
    match line.split_once(" /v1/leases/") {
        Some(("DELETE", name)) => {
            now.released.push(name.to_string());
            (202, json!({ "released": true }).to_string())
        }
        Some(("GET", _)) => (200, json!({ "lease": lease }).to_string()),
        _ => panic!("nobody asks for {line}"),
    }
}

struct Server {
    pretend: Shared,
    source: Arc<Source>,
    leases: Arc<Leases>,
    notes: PathBuf,
    /// What changed, as the pages hear it.
    told: Arc<Mutex<Vec<String>>>,
    stand_in: StandIn,
}

impl Server {
    async fn new(name: &str) -> Self {
        let pretend = Shared::default();
        let shared = pretend.clone();
        let stand_in = StandIn::new(move |asked| answer(&shared, asked)).await;
        let pool = Pool::new("Mac", &stand_in.url, Token::new("t".into())).unwrap();
        let folder = format!("devices-leases-{name}-{}", std::process::id());
        let notes = std::env::temp_dir().join(folder).join("leases.json");
        let told = Arc::new(Mutex::new(Vec::new()));
        let hears = told.clone();
        let tell = move |id: &str| hears.lock().unwrap().push(id.to_string());
        Self {
            pretend,
            source: Arc::new(Source::Pool(pool)),
            leases: Leases::new(notes.clone(), Box::new(tell)),
            notes,
            told,
            stand_in,
        }
    }

    fn set(&self, change: impl FnOnce(&mut Pretend)) {
        change(&mut self.pretend.lock().unwrap());
    }

    fn released(&self) -> usize {
        self.pretend.lock().unwrap().released.len()
    }

    fn open(&self, owner: Option<Owner>) -> Result<String, String> {
        self.open_at(&self.leases, owner)
    }

    fn open_at(&self, leases: &Arc<Leases>, owner: Option<Owner>) -> Result<String, String> {
        let model = Model {
            platform: Platform::Ios,
            name: "iPhone 17 Pro".into(),
            version: "27.0".into(),
            id: None,
            running: false,
            phone: false,
            closed_to_us: None,
        };
        leases.open("mac", self.source.clone(), LIMITS, model, owner)
    }

    /// What the leases were to be called that the pool was asked for.
    fn wishes(&self) -> Vec<Value> {
        let asked = self.stand_in.asked().into_iter();
        let wishes = asked.filter(|asked| asked.line == "POST /v1/lease-requests");
        wishes.map(|asked| asked.body["leaseId"].clone()).collect()
    }

    /// What is written down of a device.
    fn note(&self, id: &str) -> Value {
        let notes: Value = serde_json::from_slice(&std::fs::read(&self.notes).unwrap()).unwrap();
        notes[id]["what"].clone()
    }

    /// Open one in a worker that crashes afterwards: what it does by itself is
    /// over when `worker` is shut down.
    fn open_in(&self, worker: &Runtime) -> String {
        let _here = worker.enter();
        self.open(None).unwrap()
    }

    /// What a new start of the worker knows.
    fn restarted(&self) -> Arc<Leases> {
        Leases::new(self.notes.clone(), Box::new(|_| {}))
    }

    async fn until(&self, what: &str, good: impl Fn() -> bool) {
        for _ in 0..400 {
            if good() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("waited in vain for {what}");
    }

    async fn until_there(&self, leases: &Leases) {
        self.until("the device", || !leases.held().is_empty()).await;
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(self.notes.parent().unwrap());
    }
}

fn owner(id: &str) -> Option<Owner> {
    Some(Owner {
        id: id.into(),
        name: Some(format!("Chat {id}")),
    })
}

fn chat(id: &str) -> Who {
    Who::Chat {
        id: id.into(),
        session: id.into(),
    }
}

fn limits() -> HashMap<String, Limits> {
    HashMap::from([("mac".to_string(), LIMITS)])
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_device_belongs_to_the_chat_that_opened_it() {
    let server = Server::new("chat").await;
    let id = server.open(owner("1")).unwrap();
    server
        .until("the line", || {
            let coming = server.leases.coming();
            matches!(&coming[..], [(c, one)] if *c == id && one.stage == Stage::Queued(Some(3)))
        })
        .await;
    let early = server.leases.device(&id, &chat("1")).map(|_| ());
    assert!(early.unwrap_err().contains("isn't there yet"));
    let full = server.open(owner("2")).unwrap_err();
    assert!(full.contains("give one back"), "{full}");

    server.set(|p| p.line = Line::Granted);
    server.until_there(&server.leases).await;
    assert!(server.leases.coming().is_empty());
    assert!(server.leases.device(&id, &chat("1")).is_ok());
    assert!(server.leases.device(&id, &Who::Anybody).is_ok());
    let refused = server.leases.device(&id, &chat("2")).map(|_| ());
    assert!(refused.unwrap_err().contains("'Chat 1'"));
    assert!(server.leases.close_own(&id, &chat("2")).await.is_err());
    assert_eq!(server.released(), 0);

    assert_eq!(server.leases.close_own(&id, &chat("1")).await, Ok(true));
    assert_eq!(server.released(), 1);
    let gone = server.leases.device(&id, &chat("1")).map(|_| ());
    assert!(gone.unwrap_err().contains("given back"));
    assert_eq!(server.leases.close_own(&id, &chat("1")).await, Ok(false));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn waiting_can_be_called_off() {
    let server = Server::new("off").await;
    let id = server.open(owner("1")).unwrap();
    // Before that there is nothing to call off.
    server
        .until(
            "the pool to have it in line",
            || matches!(&server.leases.coming()[..], [(_, c)] if matches!(c.stage, Stage::Queued(_))),
        )
        .await;
    assert!(server.leases.close_own(&id, &chat("2")).await.is_err());
    assert_eq!(server.leases.close_own(&id, &chat("1")).await, Ok(true));
    assert!(server.leases.coming().is_empty(), "at once");
    server
        .until("the pool to hear of it", || {
            server.pretend.lock().unwrap().line == Line::Cancelled
        })
        .await;
    server
        .until("room for another", || server.open(None).is_ok())
        .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_device_called_off_too_late_goes_back() {
    let server = Server::new("late").await;
    let id = server.open(None).unwrap();
    server.set(|p| p.line = Line::Preparing);
    server
        .until(
            "the pool to begin",
            || matches!(&server.leases.coming()[..], [(_, c)] if c.stage == Stage::Preparing),
        )
        .await;
    assert_eq!(
        server.leases.close_any(&id, MODEL, "a person", None).await,
        Ok(true)
    );
    server.set(|p| p.line = Line::Granted);
    server
        .until("it to go back", || server.released() == 1)
        .await;
    assert!(server.leases.held().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn why_a_device_did_not_come_is_told_until_it_is_put_away() {
    let server = Server::new("failed").await;
    server.set(|p| p.line = Line::Failed("PROVISION_FAILED"));
    let id = server.open(None).unwrap();
    server
        .until("the reason", || {
            matches!(&server.leases.coming()[..], [(_, c)] if matches!(c.stage, Stage::Failed(_)))
        })
        .await;
    let Stage::Failed(why) = server.leases.coming()[0].1.stage.clone() else {
        panic!("it failed");
    };
    assert!(why.contains("couldn't start") && !why.contains("tok_9"));
    assert_eq!(
        server.leases.close_any(&id, MODEL, "a person", None).await,
        Ok(true)
    );
    assert!(server.leases.coming().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pool_that_is_away_for_a_moment_loses_nothing() {
    let server = Server::new("away").await;
    server.set(|p| p.down = true);
    server.open(None).unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(server.leases.coming()[0].1.stage, Stage::Asking);
    server.set(|p| (p.down, p.line) = (false, Line::Granted));
    server.until_there(&server.leases).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_restart_finds_its_devices_again_and_no_others() {
    let server = Server::new("restart").await;
    server.set(|p| p.line = Line::Granted);
    let id = server.open(owner("1")).unwrap();
    server.until_there(&server.leases).await;

    let again = server.restarted();
    server.set(|p| p.down = true);
    assert!(again.find_again("mac", &server.source).await.is_err());
    assert!(again.may_find("mac"), "the pool didn't say: asked again");
    server.set(|p| p.down = false);
    again.find_again("mac", &server.source).await.unwrap();
    assert_eq!(again.held().len(), 1, "the other lease is somebody else's");
    assert!(again.device(&id, &chat("1")).is_ok());
    assert!(again.device(&id, &chat("2")).is_err());
    assert!(!again.may_find("mac"));

    // The pool knows no such lease: it ended, or the pool just started. It is
    // looked for again for a while.
    server.set(|p| p.over = true);
    let later = server.restarted();
    later.find_again("mac", &server.source).await.unwrap();
    assert!(later.held().is_empty() && later.may_find("mac"));
    server.set(|p| p.over = false);
    later.find_again("mac", &server.source).await.unwrap();
    assert_eq!(later.held().len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_restart_goes_on_waiting_for_a_device() {
    let server = Server::new("middle").await;
    let id = server.open(owner("1")).unwrap();
    server
        .until(
            "the line",
            || matches!(&server.leases.coming()[..], [(_, c)] if c.stage == Stage::Queued(Some(3))),
        )
        .await;
    let again = server.restarted();
    again.find_again("mac", &server.source).await.unwrap();
    assert_eq!(again.coming()[0].0, id);
    server.set(|p| p.line = Line::Granted);
    server.until_there(&again).await;
    assert!(again.device(&id, &chat("1")).is_ok());

    // One that came while the worker was away is simply there, too.
    let later = server.restarted();
    later.find_again("mac", &server.source).await.unwrap();
    assert!(later.device(&id, &chat("1")).is_ok());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pool_that_leaves_the_settings_gets_its_devices_back_as_soon_as_it_can() {
    let server = Server::new("left").await;
    server.set(|p| p.line = Line::Granted);
    let id = server.open(None).unwrap();
    server.until_there(&server.leases).await;
    server.leases.look_after(&limits()).await;
    assert_eq!(server.leases.held().len(), 1);

    server.set(|p| p.down = true);
    server.leases.look_after(&HashMap::new()).await;
    let gone = server.leases.device(&id, &Who::Anybody).map(|_| ());
    assert!(gone.unwrap_err().contains("settings"));
    assert_eq!(server.released(), 0);
    server.set(|p| p.down = false);
    server.leases.look_after(&HashMap::new()).await;
    assert_eq!(server.released(), 1);
    server.leases.look_after(&HashMap::new()).await;
    assert_eq!(server.released(), 1, "once is enough");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pool_that_forgets_a_lease_for_a_moment_does_not_lose_it() {
    let server = Server::new("moment").await;
    server.set(|p| p.line = Line::Granted);
    let id = server.open(None).unwrap();
    server.until_there(&server.leases).await;
    // A gateway just started. The device is given back once it knows it again.
    server.set(|p| p.over = true);
    assert_eq!(
        server.leases.close_any(&id, MODEL, "a person", None).await,
        Ok(true)
    );
    server.leases.look_after(&limits()).await;
    assert_eq!(server.released(), 0);
    server.set(|p| p.over = false);
    server.leases.look_after(&limits()).await;
    assert_eq!(server.released(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_restart_gives_back_what_nobody_wanted_any_more() {
    let server = Server::new("owed").await;
    let first = Runtime::new().unwrap();
    let id = server.open_in(&first);
    server.set(|p| p.line = Line::Preparing);
    server
        .until(
            "the pool to begin",
            || matches!(&server.leases.coming()[..], [(_, c)] if c.stage == Stage::Preparing),
        )
        .await;
    assert_eq!(
        server.leases.close_any(&id, MODEL, "a person", None).await,
        Ok(true)
    );
    first.shutdown_background();
    // The pool can't call it off, and has no lease to give back yet.
    let again = server.restarted();
    assert!(again.may_find("mac"));
    again.find_again("mac", &server.source).await.unwrap();
    assert!(again.coming().is_empty() && again.held().is_empty());
    again.look_after(&limits()).await;
    assert_eq!(server.released(), 0);
    server.set(|p| p.line = Line::Granted);
    server
        .until("it to go back", || server.released() == 1)
        .await;
    assert!(again.held().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_restart_calls_off_what_nobody_waits_for() {
    let server = Server::new("call-off").await;
    let first = Runtime::new().unwrap();
    let id = server.open_in(&first);
    server
        .until("the pool's answer", || {
            server.note(&id)["coming"]["request"] == "req_1"
        })
        .await;
    first.shutdown_background();
    // Nobody heard of it: the pool is away.
    server.set(|p| p.down = true);
    assert_eq!(
        server.leases.close_any(&id, MODEL, "a person", None).await,
        Ok(true)
    );
    server.set(|p| p.down = false);
    let again = server.restarted();
    again.find_again("mac", &server.source).await.unwrap();
    server
        .until("the pool to hear of it", || {
            server.pretend.lock().unwrap().line == Line::Cancelled
        })
        .await;
    assert!(again.coming().is_empty());
    server
        .until("its note to go", || server.note(&id).is_null())
        .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_a_restart_left_takes_its_place() {
    let server = Server::new("place").await;
    server.set(|p| p.line = Line::Granted);
    server.open(owner("1")).unwrap();
    server.until_there(&server.leases).await;

    let again = server.restarted();
    let open = || server.open_at(&again, None);
    // The pool wasn't asked for it yet.
    assert!(open().unwrap_err().contains("just started"));
    again.find_again("mac", &server.source).await.unwrap();
    assert!(open().unwrap_err().contains("give one back"));
    assert_eq!(server.wishes().len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_the_source_knows_nothing_of_takes_no_place() {
    let server = Server::new("no-place").await;
    server.set(|p| p.line = Line::Granted);
    server.open(None).unwrap();
    server.until_there(&server.leases).await;
    let again = server.restarted();
    server.set(|p| p.over = true);
    assert!(again.has_room("mac", LIMITS).is_err());
    again.find_again("mac", &server.source).await.unwrap();
    assert!(again.may_find("mac"), "it is still looked for");
    assert_eq!(again.has_room("mac", LIMITS), Ok(()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_can_not_be_noted_is_not_asked_for() {
    let server = Server::new("full").await;
    // A file where the folder of the notes would be.
    let folder = server.notes.parent().unwrap();
    std::fs::write(folder, "").unwrap();
    let refused = server.open(None).unwrap_err();
    assert!(refused.contains("could not note"), "{refused}");
    assert!(server.leases.coming().is_empty());
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(server.stand_in.asked().is_empty());
    std::fs::remove_file(folder).unwrap();
    server.open(None).unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_wish_whose_answer_nobody_can_read_is_not_lost() {
    let server = Server::new("mumbles").await;
    server.set(|p| (p.mumbles, p.line) = (true, Line::Granted));
    let id = server.open(None).unwrap();
    server.until_there(&server.leases).await;
    assert_eq!(server.leases.held()[0].0, id);
    let wishes = server.wishes();
    assert_eq!(wishes.len(), 2);
    assert_eq!(wishes[0], wishes[1], "the same wish");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_that_arrives_is_never_in_neither_list() {
    let server = Server::new("moment-of").await;
    server.set(|p| p.line = Line::Granted);
    server.open(None).unwrap();
    for _ in 0..200_000 {
        let (held, coming) = server.leases.all();
        assert_eq!(held.len() + coming.len(), 1);
        if !held.is_empty() {
            return;
        }
        tokio::task::yield_now().await;
    }
    server.until_there(&server.leases).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pool_that_leaves_while_a_device_is_on_its_way_is_told_and_noted() {
    let server = Server::new("leaves").await;
    let first = Runtime::new().unwrap();
    let id = server.open_in(&first);
    server.set(|p| p.line = Line::Preparing);
    server
        .until(
            "the pool to begin",
            || matches!(&server.leases.coming()[..], [(_, c)] if c.stage == Stage::Preparing),
        )
        .await;
    first.shutdown_background();
    server.told.lock().unwrap().clear();
    assert_eq!(server.note(&id)["coming"]["unwanted"], false);
    server.leases.look_after(&HashMap::new()).await;
    assert_eq!(server.note(&id)["coming"]["unwanted"], true);
    assert_eq!(*server.told.lock().unwrap(), std::slice::from_ref(&id));
    // Once is enough.
    server.leases.look_after(&HashMap::new()).await;
    assert_eq!(server.told.lock().unwrap().len(), 1);

    // The pool is back in the settings, and the worker starts again.
    let again = server.restarted();
    again.find_again("mac", &server.source).await.unwrap();
    assert!(again.coming().is_empty());
    server.set(|p| p.line = Line::Granted);
    server
        .until("it to go back", || server.released() == 1)
        .await;
    assert!(again.held().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_a_person_opened_is_closed_only_by_the_call_that_asks() {
    let server = Server::new("asks").await;
    server.set(|p| p.line = Line::Granted);
    let id = server.open(None).unwrap();
    server.until_there(&server.leases).await;
    for who in [chat("1"), Who::Anybody] {
        let refused = server.leases.close_own(&id, &who).await.unwrap_err();
        for part in ["devices::close-any", id.as_str(), MODEL, "a person"] {
            assert!(refused.contains(part), "{refused}");
        }
    }
    // What the person was shown has to be this device.
    for (model, by) in [("iPhone 16", "a person"), (MODEL, "Chat 1")] {
        assert!(server.leases.close_any(&id, model, by, None).await.is_err());
    }
    assert_eq!(server.released(), 0);
    assert_eq!(
        server.leases.close_any(&id, MODEL, "a person", None).await,
        Ok(true)
    );
    assert_eq!(server.released(), 1);
    assert_eq!(
        server.leases.close_any(&id, MODEL, "a person", None).await,
        Ok(false)
    );
}
