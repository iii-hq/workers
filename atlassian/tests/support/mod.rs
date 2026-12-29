//! An Atlassian on this machine, and a vault in memory.
#![allow(dead_code)]
pub mod live;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use atlassian::config::Live;
use atlassian::connection::{Atlassian, Places, Timing};
use atlassian::error::{Failure, Res, codes};
use atlassian::secret::Secret;
use atlassian::vault::Vault;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde_json::{Value, json};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

pub const EMAIL: &str = "ana@example.com";
pub const HOST: &str = "example.atlassian.net";
pub const CLOUD_ID: &str = "11223344-a1b2-3b33-c444-def123456789";
/// How long a locked account rests here.
pub const LOCKED: Duration = Duration::from_millis(900);
/// Part of every token here, to look for where none may be.
pub const MARK: &str = "made-up";

pub const AT_SITE: &str = "/example.atlassian.net/rest/api/3/myself";
pub const AT_GATEWAY: &str =
    "/gateway/ex/jira/11223344-a1b2-3b33-c444-def123456789/rest/api/3/myself";
pub const TENANT: &str = "/example.atlassian.net/_edge/tenant_info";

#[derive(Default)]
pub struct MemoryVault(Mutex<Option<String>>);

impl MemoryVault {
    pub fn put(&self, token: &str) {
        *self.0.lock().unwrap() = Some(token.to_owned());
    }
}

#[async_trait::async_trait]
impl Vault for MemoryVault {
    async fn read(&self, reference: &str) -> Res<Secret> {
        assert_eq!(reference, "secret://ATLASSIAN_TOKEN");
        let token = self.0.lock().unwrap().clone();
        token
            .map(Secret::new)
            .ok_or_else(|| Failure::new(codes::TOKEN_MISSING, "none"))
    }
}

pub struct World {
    pub server: MockServer,
    pub vault: Arc<MemoryVault>,
    pub live: Arc<Live>,
    pub atlassian: Arc<Atlassian>,
}

pub fn settings() -> Value {
    json!({ "sites": { "example": {
        "address": HOST, "email": EMAIL, "token": "secret://ATLASSIAN_TOKEN",
    } } })
}

pub fn answer(status: u16, body: Value) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_json(body)
}

pub fn person() -> ResponseTemplate {
    answer(200, json!({ "accountId": "a1", "emailAddress": EMAIL }))
}

pub fn no() -> ResponseTemplate {
    answer(401, json!({ "message": "Client must be authenticated" }))
}

impl World {
    pub async fn new() -> Self {
        let server = MockServer::start().await;
        let vault = Arc::new(MemoryVault::default());
        vault.put("token-made-up-1");
        let live = Arc::new(Live::default());
        live.apply(&settings());
        assert_eq!(live.problem(), None);
        let timing = Timing {
            request: Duration::from_millis(700),
            locked: LOCKED,
        };
        let places = Places::standing_in(server.uri().parse().unwrap());
        let atlassian = Atlassian::new(vault.clone(), places, timing);
        Self {
            server,
            vault,
            live,
            atlassian: Arc::new(atlassian),
        }
    }

    /// From now on this path answers so.
    pub async fn at(&self, place: &str, reply: ResponseTemplate) {
        self.on("GET", place, reply).await;
    }

    /// The same for another kind of request.
    pub async fn on(&self, kind: &str, place: &str, reply: ResponseTemplate) {
        // The newest counts.
        Mock::given(method(kind))
            .and(path(place))
            .respond_with(reply)
            .with_priority(self.next_priority())
            .mount(&self.server)
            .await;
    }

    fn next_priority(&self) -> u8 {
        static LEFT: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(250);
        LEFT.fetch_sub(1, std::sync::atomic::Ordering::SeqCst)
    }

    pub async fn tenant(&self) {
        self.at(TENANT, answer(200, json!({ "cloudId": CLOUD_ID })))
            .await;
    }

    pub async fn requests(&self) -> Vec<Request> {
        self.server.received_requests().await.unwrap()
    }

    /// What was sent to change something.
    pub async fn changes(&self) -> Vec<(String, String, Value)> {
        let mut all = self.requests().await;
        all.retain(|request| request.method.as_str() != "GET");
        let told = all.iter().map(|request| {
            let body = serde_json::from_slice(&request.body).unwrap();
            let path = request.url.path().to_owned();
            (request.method.to_string(), path, body)
        });
        told.collect()
    }

    /// The paths asked so far.
    pub async fn asked(&self) -> Vec<String> {
        let all = self.requests().await;
        all.iter()
            .map(|request| request.url.path().to_owned())
            .collect()
    }

    pub async fn status(&self) -> Value {
        let status = atlassian::status::status(&self.live, &self.atlassian).await;
        serde_json::to_value(status).unwrap()
    }
}

/// The header a request with this token carries.
pub fn basic(token: &str) -> String {
    format!("Basic {}", BASE64.encode(format!("{EMAIL}:{token}")))
}
