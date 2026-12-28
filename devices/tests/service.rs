//! Pools from the settings with their tokens, and a device's use, against a
//! stand-in pool and a stand-in for the `secrets` worker.

mod support;

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use devices::commands::Do;
use devices::config::WorkerConfig;
use devices::leases::{Leases, Owner, Who};
use devices::places::Places;
use devices::pool::Token;
use devices::secrets::{Missing, Read, Secret};
use devices::service::Devices;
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
    let lease =
        json!({ "id": "lse_1", "platform": "ios", "device": "iPhone 17 Pro", "os": "27.0" });
    let body = match asked.line.as_str() {
        "GET /v1/identity" => {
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
        let (says, count) = (secret.clone(), read.clone());
        let token: Read = Arc::new(move |reference| {
            assert_eq!(reference, "secret://MAC");
            count.fetch_add(1, Ordering::SeqCst);
            let said = says.lock().unwrap().clone();
            // Stored anew whenever it is another one.
            Box::pin(async move {
                said.map(|value| Secret {
                    token: Token::new(value.to_string()),
                    stored: Some(value.to_string()),
                })
            })
        });
        let folder =
            std::env::temp_dir().join(format!("devices-service-{name}-{}", std::process::id()));
        let leases = Leases::new(folder.join("leases.json"), Box::new(|_| {}));
        Self {
            devices: Devices::new(
                config.unwrap().into_shared(),
                leases,
                token,
                Places::new(folder.join("places.json")),
            ),
            secret,
            read,
            stand_in,
            folder,
        }
    }

    fn answers(&self, secret: Result<&'static str, Missing>) {
        *self.secret.lock().unwrap() = secret;
        self.devices.read_tokens_again();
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
    server.devices.pool("mac").await.unwrap();
    server.devices.pool("mac").await.unwrap();
    assert_eq!(server.read.load(Ordering::SeqCst), 1);
    assert_eq!(server.times("GET /v1/identity"), 1);

    // The same one again: nothing to check.
    server.devices.read_tokens_again();
    server.devices.pool("mac").await.unwrap();
    assert_eq!(server.read.load(Ordering::SeqCst), 2);
    assert_eq!(server.times("GET /v1/identity"), 1);

    server.answers(Ok("slk_second"));
    let (pool, _) = server.devices.pool("mac").await.unwrap();
    assert!(pool.has(&Token::new("slk_second".into())));
    assert_eq!(server.times("GET /v1/identity"), 2);

    server.answers(Ok("slk_operator"));
    let refused = server.devices.pool("mac").await.map(|_| ()).unwrap_err();
    assert!(refused.why.contains("--role agent"), "{refused:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_token_taken_away_ends_its_use_and_a_restarting_secrets_worker_does_not() {
    let server = Server::new("missing").await;
    server.devices.pool("mac").await.unwrap();
    server.answers(missing(false));
    server.devices.pool("mac").await.unwrap();
    server.answers(missing(true));
    assert!(server.devices.pool("mac").await.is_err());
    // From then on not even an answer that never came brings it back.
    server.answers(missing(false));
    assert!(server.devices.pool("mac").await.is_err());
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
    let refused = server.devices.pool("mac").await.map(|_| ()).unwrap_err();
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
        let refused = server.devices.pool("mac").await.map(|_| ()).unwrap_err();
        assert!(refused.why.contains("store the token again"), "{refused:?}");
        assert!(other.asked().is_empty());
    }
    server.answers(Ok("slk_given_again"));
    server.devices.pool("mac").await.unwrap();
    assert!(!other.asked().is_empty());
}
