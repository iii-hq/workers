//! Pools from the settings with their tokens, and a device's use, against a
//! stand-in pool and a stand-in for the `secrets` worker.

mod support;

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use devices::allowed::{Allowed, What};
use devices::commands::Do;
use devices::config::WorkerConfig;
use devices::expo::Near;
use devices::leases::{Leases, Owner, Stage, Who};
use devices::places::Places;
use devices::secrets::{Change, Missing, Read, Secret};
use devices::service::{Devices, Pay};
use devices::source::Token;
use futures_util::StreamExt;
use serde_json::json;
use support::{Asked, StandIn};

/// One frame of the picture stream.
fn frame(tag: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = (payload.len() as u32 + 1).to_be_bytes().to_vec();
    out.push(tag);
    out.extend_from_slice(payload);
    out
}

fn answer(asked: &Asked) -> (u16, String) {
    let lease = json!({ "id": "lse_1", "platform": "ios", "device": "iPhone 17 Pro", "os": "27.0",
            "udid": "R5CT10" });
    let body = match asked.line.as_str() {
        "GET /v1/identity" => {
            if asked.headers.contains("slk_slow") {
                std::thread::sleep(Duration::from_millis(500));
            }
            let role = if asked.headers.contains("slk_operator") {
                "operator"
            } else {
                "agent"
            };
            json!({ "principal": "p", "name": "iii-server", "role": role, "via": "token" })
        }
        "GET /v1/catalog" => json!({ "platforms": [
            { "platform": "ios", "modelRuntimes": { "iPhone 17 Pro": ["27.0"] } }
        ] }),
        "GET /v1/status" => {
            let phone = |serial: &str, state: &str, worker: &str| {
                json!({ "spec": { "platform": "ios", "model": "iPhone 17 Pro", "osVersion": "26.1" },
                    "state": state, "physical": true, "class": "phone", "workerId": worker,
                    "driverDeviceId": serial })
            };
            json!({
                "workers": [{ "id": "w1", "connection": "connected", "drained": false },
                    { "id": "w2", "connection": "connected", "drained": true }],
                "devices": [phone("R5CT10", "ready", "w1"), phone("R5CT11", "leased", "w1"),
                    phone("R5CT12", "absent", "w1"), phone("R5CT13", "ready", "w2")]
            })
        }
        "POST /v1/lease-requests" => {
            let request =
                json!({ "request": { "id": "req_1", "state": "granted", "lease": lease } });
            return (201, request.to_string());
        }
        "GET /v1/lease-requests/req_1?wait=50" => {
            json!({ "request": { "id": "req_1", "state": "granted", "lease": lease } })
        }
        "DELETE /v1/leases/lse_1" => json!({ "released": true }),
        "GET /v1/leases/lse_1" => json!({ "lease": lease }),
        "GET /v1/leases/lse_1/stream" => {
            let meta = br#"{"codec":"h264","width":10,"height":20,"fps":30}"#;
            let mut out = frame(0x05, meta);
            out.extend(frame(0x02, b"picture"));
            out.extend(frame(0x07, br#"{"reason":"expired"}"#));
            return (200, String::from_utf8(out).unwrap());
        }
        "POST /v1/leases/lse_1/exec" if asked.body["args"][0] == "pbcopy" => {
            return (200, "event: exit\ndata: {\"exitCode\":0}\n\n".into());
        }
        "POST /v1/leases/lse_1/exec" => {
            let error = json!({ "error": { "code": "EXEC_LEASE_ENDED", "message": "lse_1" } });
            return (409, error.to_string());
        }
        other => panic!("nobody asks for {other}"),
    };
    (200, body.to_string())
}

struct Server {
    devices: Arc<Devices>,
    /// What the `secrets` worker answers, and how often it was asked.
    secret: Arc<Mutex<Result<&'static str, Missing>>>,
    read: Arc<AtomicUsize>,
    /// Who may read the secret was changed so many times.
    touched: Arc<AtomicUsize>,
    stand_in: StandIn,
    folder: PathBuf,
}

impl Server {
    async fn new(name: &str) -> Self {
        let stand_in = StandIn::new(answer).await;
        let config = WorkerConfig::from_json(&json!({ "pools": [
            { "id": "mac", "name": "Mac", "url": stand_in.url, "token": "secret://MAC" }
        ] }));
        let secret = Arc::new(Mutex::new(Ok("slk_first")));
        let read = Arc::new(AtomicUsize::new(0));
        let touched = Arc::new(AtomicUsize::new(0));
        let (says, count, others) = (secret.clone(), read.clone(), touched.clone());
        let token: Read = Arc::new(move |reference| {
            assert_eq!(reference, "secret://MAC");
            count.fetch_add(1, Ordering::SeqCst);
            let said = says.lock().unwrap().clone();
            let others = others.load(Ordering::SeqCst);
            // Stored anew whenever it is another one.
            Box::pin(async move {
                said.map(|value| Secret {
                    token: Token::new(value.to_string()),
                    change: Some(Change {
                        at: format!("{value} {others}"),
                        stored: Some(format!("{value} 0")),
                    }),
                })
            })
        });
        let folder =
            std::env::temp_dir().join(format!("devices-service-{name}-{}", std::process::id()));
        let leases = Leases::new(folder.join("leases.json"), Box::new(|_| {}));
        Self {
            devices: Devices::with(
                config.unwrap().into_shared(),
                leases,
                token,
                Places::new(folder.join("places.json")),
                Near::new(&folder),
            ),
            secret,
            read,
            touched,
            stand_in,
            folder,
        }
    }

    fn answers(&self, secret: Result<&'static str, Missing>) {
        *self.secret.lock().unwrap() = secret;
        self.devices.sources.read_tokens_again();
    }

    async fn open(&self, chat: &str) -> String {
        let owner = Owner {
            id: chat.into(),
            name: None,
        };
        let opened = self.devices.open(None, "iphone 17 pro", Some(owner)).await;
        opened.unwrap();
        for _ in 0..250 {
            if let Some((id, _)) = self.devices.leases.held().pop() {
                return id;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("waited in vain for the device");
    }

    fn times(&self, line: &str) -> usize {
        self.stand_in
            .asked()
            .iter()
            .filter(|asked| asked.line == line)
            .count()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

fn missing(for_sure: bool) -> Result<&'static str, Missing> {
    Err(Missing {
        why: "no token".into(),
        for_sure,
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_token_is_read_once_and_again_when_it_changed() {
    let server = Server::new("token").await;
    server.devices.sources.reach("mac").await.unwrap();
    server.devices.sources.reach("mac").await.unwrap();
    assert_eq!(server.read.load(Ordering::SeqCst), 1);
    assert_eq!(server.times("GET /v1/identity"), 1);

    // The same one again: nothing to check.
    server.devices.sources.read_tokens_again();
    server.devices.sources.reach("mac").await.unwrap();
    assert_eq!(server.read.load(Ordering::SeqCst), 2);
    assert_eq!(server.times("GET /v1/identity"), 1);

    server.answers(Ok("slk_second"));
    let (source, _) = server.devices.sources.reach("mac").await.unwrap();
    assert!(source.has(&Token::new("slk_second".into())));
    assert_eq!(server.times("GET /v1/identity"), 2);

    server.answers(Ok("slk_operator"));
    let refused = server
        .devices
        .sources
        .reach("mac")
        .await
        .map(|_| ())
        .unwrap_err();
    assert!(refused.why.contains("--role agent"), "{refused:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_token_taken_away_ends_its_use_and_a_restarting_secrets_worker_does_not() {
    let server = Server::new("missing").await;
    server.devices.sources.reach("mac").await.unwrap();
    server.answers(missing(false));
    server.devices.sources.reach("mac").await.unwrap();
    server.answers(missing(true));
    assert!(server.devices.sources.reach("mac").await.is_err());
    // From then on not even an answer that never came brings it back.
    server.answers(missing(false));
    assert!(server.devices.sources.reach("mac").await.is_err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_model_is_found_by_its_name_and_a_pools_trouble_is_told() {
    let server = Server::new("models").await;
    let none = server.devices.open(None, "iPhone 3G", None).await;
    assert!(none.unwrap_err().contains("devices::models"));
    let unknown = server.devices.open(Some("other"), "iPhone 17 Pro", None);
    assert!(unknown.await.is_err());
    server.answers(missing(true));
    let trouble = server.devices.open(None, "iPhone 17 Pro", None).await;
    assert_eq!(trouble.unwrap_err(), "no token");
}

const PHONE: &str = "phone:R5CT10";
/// Another of the same kind. The made-up pool always lends the first.
const TWIN: &str = "phone:R5CT11";

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pools_phones_are_nobodys_until_this_computer_allows_them() {
    let server = Server::new("phones").await;
    std::fs::create_dir_all(&server.folder).unwrap();
    let phones = async |person: bool| {
        let models = server.devices.models(None, person).await;
        let models = models.into_iter().next().unwrap().1.unwrap();
        let phones = models.into_iter().filter(|m| m.phone);
        phones
            .map(|m| (m.id.unwrap(), m.closed_to_us))
            .collect::<Vec<_>>()
    };
    let open = async |model: &str, owner: Option<Owner>, pay: Pay| {
        server.devices.open_paying(None, model, owner, pay).await
    };
    let allowed = Allowed::new(&server.folder);
    let pool = server.stand_in.url.clone();
    let allow = |serial: &str| {
        let what = What::Phone {
            serial: serial.into(),
            pool: pool.clone(),
            until_i_say_no: false,
        };
        allowed.run(Some(what)).unwrap();
    };

    // A person reads what to type, and an agent hears of none.
    assert_eq!(phones(false).await, []);
    assert_eq!(server.times("GET /v1/status"), 0, "nobody asked for them");
    let all = phones(true).await;
    let ids: Vec<_> = all.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(ids, [PHONE, TWIN], "one is away, another's computer too");
    let why = all[0].1.as_deref().unwrap();
    assert!(
        why.contains("serial number R5CT10, and not allowed yet"),
        "{why}"
    );
    let how = server.devices.to_allow("mac", "R5CT10").unwrap();
    assert!(how.contains("phone R5CT10 --pool \"http"), "{how}");
    let refused = open(PHONE, None, Pay::Yes).await.unwrap_err();
    assert_eq!(refused, format!("{why}: {how}"));

    allow("R5CT10");
    let all = phones(true).await;
    assert!(all[0].1.is_none() && all[1].1.is_some(), "that one alone");
    assert_eq!(server.devices.to_allow("mac", "R5CT10"), None);

    // An agent gets none, whatever it says, and none by a simulator's name.
    let agent = Owner {
        id: "1".into(),
        name: None,
    };
    for (owner, pay) in [
        (Some(agent.clone()), Pay::Chat),
        (Some(agent.clone()), Pay::No),
        (None, Pay::Agent),
    ] {
        let refused = open(PHONE, owner, pay).await.unwrap_err();
        assert!(refused.contains("real phone"), "{refused}");
    }
    assert_eq!(server.times("POST /v1/lease-requests"), 0);
    let wish = || {
        let asked = server.stand_in.asked().into_iter();
        let mut wishes = asked.filter(|a| a.line == "POST /v1/lease-requests");
        wishes.next_back().unwrap().body
    };
    let simulator = server.open("1").await;
    assert!(!simulator.ends_with("-phone"), "{simulator}");
    assert!(wish().get("physical").is_none());
    let leases = &server.devices.leases;
    leases.close_own(&simulator, &chat("1")).await.unwrap();

    let id = open(PHONE, None, Pay::No).await.unwrap();
    assert!(id.ends_with("-phone"), "{id}");
    until(|| !leases.held().is_empty()).await;
    assert_eq!(
        (&wish()["physical"], &wish()["os"]),
        (&json!(true), &json!("26.1"))
    );
    // Open, it is still nobody's but the person's.
    for who in [chat("1"), Who::Anybody] {
        let refused = server.devices.begin(&id, &who).await.map(|_| ());
        assert!(refused.unwrap_err().contains("real phone"), "{who:?}");
    }
    server.devices.begin(&id, &Who::Person).await.unwrap();
    // Taken back at the computer, it holds at once, and the phone goes back.
    let no = What::NoPhone {
        serial: "R5CT10".into(),
    };
    allowed.run(Some(no)).unwrap();
    let over = server.devices.begin(&id, &Who::Person).await.map(|_| ());
    assert!(over.unwrap_err().contains("isn't allowed any more"));
    server.devices.look_after().await;
    assert!(leases.held().is_empty());

    // The pool knows models, not which phone was meant.
    allow("R5CT11");
    open(TWIN, None, Pay::No).await.unwrap();
    let failed = || {
        let coming = leases.coming();
        coming.into_iter().find_map(|(_, c)| match c.stage {
            Stage::Failed(why) => Some(why),
            _ => None,
        })
    };
    until(|| failed().is_some()).await;
    assert!(failed().unwrap().contains("another phone of the same kind"));
    assert!(leases.held().is_empty());
    until(|| server.times("DELETE /v1/leases/lse_1") == 3).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unplugged_phone_has_to_be_allowed_again() {
    let server = Server::new("unplugged").await;
    std::fs::create_dir_all(&server.folder).unwrap();
    let allowed = Allowed::new(&server.folder);
    let url = devices::pool::address(&server.stand_in.url).unwrap();
    for (serial, until_i_say_no) in [("R5CT10", false), ("GONE1", false), ("GONE2", true)] {
        let what = What::Phone {
            serial: serial.into(),
            pool: server.stand_in.url.clone(),
            until_i_say_no,
        };
        allowed.run(Some(what)).unwrap();
    }
    server.devices.sources.reach("mac").await.unwrap();
    server.devices.look_after().await;
    // Another one than the worker's own, as after a restart.
    let allowed = Allowed::new(&server.folder);
    assert_eq!(allowed.phones_of(&url), ["R5CT10", "GONE2"]);
}

async fn until(good: impl Fn() -> bool) {
    for _ in 0..400 {
        if good() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("waited in vain");
}

fn chat(id: &str) -> Who {
    Who::Chat {
        id: id.into(),
        session: id.into(),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn another_chat_can_not_use_a_device() {
    let server = Server::new("chats").await;
    let id = server.open("1").await;
    assert!(server.devices.begin(&id, &chat("2")).await.is_err());
    let using = server.devices.begin(&id, &chat("1")).await.unwrap();
    let back = server.devices.press(&using, "back").await;
    assert!(back.unwrap_err().contains("no back button"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_picture_goes_on_as_it_came_and_its_end_is_taken_note_of() {
    let server = Server::new("picture").await;
    let id = server.open("1").await;
    let using = server.devices.begin(&id, &Who::Anybody).await.unwrap();
    let picture = server.devices.watch(&using).await.unwrap();
    let pieces: Vec<_> = picture.collect().await;
    let bytes: Vec<u8> = pieces.into_iter().flat_map(Result::unwrap).collect();
    assert!(bytes.ends_with(&frame(0x07, br#"{"reason":"expired"}"#)));
    assert!(bytes.windows(7).any(|w| w == b"picture"));
    assert!(server.devices.leases.held().is_empty(), "the lease ended");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_command_on_a_lease_that_is_over_ends_the_device_here() {
    let server = Server::new("over").await;
    let id = server.open("1").await;
    let using = server.devices.begin(&id, &chat("1")).await.unwrap();
    let launched = server.devices.run(&using, Do::Launch("com.example.App"));
    assert!(launched.await.is_err());
    let gone = server.devices.begin(&id, &chat("1")).await;
    assert!(gone.map(|_| ()).unwrap_err().contains("gone"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_texts_at_once_do_not_get_onto_each_others_clipboard() {
    const V: u64 = 0x19;
    let server = Server::new("clipboard").await;
    let id = server.open("1").await;
    let using = server.devices.begin(&id, &chat("1")).await.unwrap();
    let (one, other) = tokio::join!(
        server.devices.type_text(&using, "grün"),
        server.devices.type_text(&using, "größer")
    );
    one.and(other).unwrap();
    let done = || {
        let asked = server.stand_in.asked().into_iter();
        let done = asked.filter_map(|asked| {
            let copied = asked.body["stdin"].as_str().map(String::from);
            let pasted = asked.body["usage"] == V && asked.body["type"] == "down";
            copied.or(pasted.then(|| "pasted".to_string()))
        });
        done.collect::<Vec<_>>()
    };
    until(|| done().len() == 4).await;
    let done = done();
    assert_eq!((done[1].as_str(), done[3].as_str()), ("pasted", "pasted"));
    let mut texts = [done[0].as_str(), done[2].as_str()];
    texts.sort_unstable();
    assert_eq!(texts, ["größer", "grün"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_device_goes_back_when_its_pool_or_that_pools_token_is_taken_away() {
    let server = Server::new("removed").await;
    server.open("1").await;
    // The secrets worker is only away: nothing changes.
    server.answers(missing(false));
    server.devices.look_after().await;
    assert_eq!(server.devices.leases.held().len(), 1);
    server.answers(missing(true));
    server.devices.look_after().await;
    assert!(server.devices.leases.held().is_empty());
    assert_eq!(server.times("DELETE /v1/leases/lse_1"), 1);

    server.answers(Ok("slk_first"));
    server.open("1").await;
    server.devices.config.store(Arc::default());
    server.devices.look_after().await;
    assert!(server.devices.leases.held().is_empty());
    assert_eq!(server.times("DELETE /v1/leases/lse_1"), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pool_that_is_wrong_in_the_settings_is_told_and_not_asked() {
    let server = Server::new("wrong").await;
    let wrong = WorkerConfig::from_json(&json!({ "pools": [
        { "id": "mac", "name": "Mac", "url": server.stand_in.url, "token": "slk_plain" }
    ] }));
    server.devices.config.store(Arc::new(wrong.unwrap()));
    let refused = server
        .devices
        .sources
        .reach("mac")
        .await
        .map(|_| ())
        .unwrap_err();
    assert!(refused.why.contains("secrets worker") && !refused.why.contains("slk_plain"));
    assert_eq!(server.read.load(Ordering::SeqCst), 0);
    assert!(server.stand_in.asked().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_token_belongs_to_one_address() {
    let server = Server::new("moved").await;
    server.devices.settle_in().await;
    let other = StandIn::new(answer).await;
    // In every spelling of its name.
    for name in ["secret://MAC", "SECRET://MAC", " secret://MAC "] {
        let moved = WorkerConfig::from_json(&json!({ "pools": [
            { "id": "mac", "name": "Mac", "url": other.url, "token": name }
        ] }));
        server.devices.config.store(Arc::new(moved.unwrap()));
        server.devices.settle_in().await;
        let refused = server
            .devices
            .sources
            .reach("mac")
            .await
            .map(|_| ())
            .unwrap_err();
        assert!(refused.why.contains("store the token again"), "{refused:?}");
        assert!(other.asked().is_empty());
    }
    // Somebody else may read it now: nobody stored it again.
    server.touched.store(1, Ordering::SeqCst);
    server.devices.settle_in().await;
    assert!(server.devices.sources.reach("mac").await.is_err());
    assert!(other.asked().is_empty());
    server.touched.store(0, Ordering::SeqCst);
    server.answers(Ok("slk_given_again"));
    server.devices.sources.reach("mac").await.unwrap();
    assert!(!other.asked().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_old_token_does_not_come_back_over_a_new_one() {
    let server = Server::new("stale").await;
    server.answers(Ok("slk_slow"));
    let devices = server.devices.clone();
    let old = tokio::spawn(async move {
        let reached = devices.sources.reach("mac").await;
        reached.map(|(source, _)| source)
    });
    until(|| server.times("GET /v1/identity") == 1).await;
    // While the pool still looks at the old one.
    server.answers(Ok("slk_the_new_one"));
    let new = Token::new("slk_the_new_one".into());
    let (source, _) = server.devices.sources.reach("mac").await.unwrap();
    assert!(source.has(&new));
    assert!(old.await.unwrap().unwrap().has(&new), "it was read again");
    assert!(server.devices.sources.connected("mac").unwrap().has(&new));
}
