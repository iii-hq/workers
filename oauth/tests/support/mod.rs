//! A provider and a vault to try the worker with, and a browser that keeps its cookies.
#![allow(dead_code)]

pub mod engine;
pub mod live;
pub mod traces;

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use oauth::config::Live;
use oauth::error::Trouble;
use oauth::pages::HttpReply;
use oauth::provider::ProviderClient;
use oauth::secret::Secret;
use oauth::store::{Held, Record, Vault, secret_name};
use oauth::tokens::unix_now;
use oauth::worker::Worker;
use serde_json::{Value, json};
use url::Url;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

pub const APP_SECRET: &str = "app-secret-made-up";
/// Part of every token and code here, to look for where none may be.
pub const MARK: &str = "made-up";

pub type Form = HashMap<String, String>;

#[derive(Default)]
struct Book {
    /// Every token request.
    asked: Vec<Form>,
    revoked: Vec<Form>,
    /// What to answer next; then a fresh pair of tokens each time.
    next: VecDeque<ResponseTemplate>,
    given: usize,
}

/// An OAuth provider on this machine.
pub struct StandIn {
    pub(super) server: MockServer,
    book: Arc<Mutex<Book>>,
}

pub(super) fn form(request: &Request) -> Form {
    url::form_urlencoded::parse(&request.body)
        .into_owned()
        .collect()
}

/// A token answer.
pub fn tokens(access: &str, refresh: Option<&str>, expires_in: u64) -> Value {
    let mut answer = json!({
        "access_token": access,
        "token_type": "Bearer",
        "expires_in": expires_in,
    });
    if let Some(refresh) = refresh {
        answer["refresh_token"] = json!(refresh);
    }
    answer
}

pub fn answer(status: u16, body: Value) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_json(body)
}

impl StandIn {
    pub(super) async fn empty() -> Self {
        Self {
            server: MockServer::start().await,
            book: Arc::default(),
        }
    }

    pub async fn start() -> Self {
        Self::described(json!({})).await
    }

    /// With more in its description, or something else.
    pub async fn described(more: Value) -> Self {
        let Self { server, book } = Self::empty().await;
        let base = server.uri();
        let mut description = json!({
            "issuer": base,
            "authorization_endpoint": format!("{base}/authorize"),
            "token_endpoint": format!("{base}/token"),
            "revocation_endpoint": format!("{base}/revoke"),
            "code_challenge_methods_supported": ["S256"],
            "token_endpoint_auth_methods_supported": ["client_secret_post"],
        });
        for (key, value) in more.as_object().unwrap() {
            description[key] = value.clone();
        }
        Mock::given(method("GET"))
            .and(path("/.well-known/openid-configuration"))
            .respond_with(answer(200, description))
            .mount(&server)
            .await;
        let own = book.clone();
        Mock::given(method("POST"))
            .and(path("/token"))
            .respond_with(move |request: &Request| {
                let mut book = own.lock().unwrap();
                book.asked.push(form(request));
                if let Some(next) = book.next.pop_front() {
                    return next;
                }
                book.given += 1;
                let n = book.given;
                let access = format!("access-{MARK}-{n}");
                let refresh = format!("refresh-{MARK}-{n}");
                answer(200, tokens(&access, Some(&refresh), 3_600))
            })
            .mount(&server)
            .await;
        let own = book.clone();
        Mock::given(method("POST"))
            .and(path("/revoke"))
            .respond_with(move |request: &Request| {
                own.lock().unwrap().revoked.push(form(request));
                ResponseTemplate::new(200)
            })
            .mount(&server)
            .await;
        Self { server, book }
    }

    pub fn uri(&self) -> String {
        self.server.uri()
    }

    /// Answers the next token request with this.
    pub fn next(&self, reply: ResponseTemplate) {
        self.book.lock().unwrap().next.push_back(reply);
    }

    pub fn asked(&self) -> Vec<Form> {
        self.book.lock().unwrap().asked.clone()
    }

    pub fn revoked(&self) -> Vec<Form> {
        self.book.lock().unwrap().revoked.clone()
    }

    /// Every request of any kind.
    pub async fn requests(&self) -> usize {
        self.server.received_requests().await.unwrap().len()
    }
}

#[derive(Default)]
struct Shelf {
    values: BTreeMap<String, String>,
    down: bool,
    /// So many writes fail from now on.
    failing_swaps: usize,
    swaps: usize,
}

/// `secrets`, as far as `oauth` sees it.
#[derive(Default)]
pub struct MemoryVault(Mutex<Shelf>);

impl MemoryVault {
    pub fn put(&self, name: &str, value: &str) {
        let mut shelf = self.0.lock().unwrap();
        shelf.values.insert(name.to_owned(), value.to_owned());
    }

    pub fn has(&self, name: &str) -> Option<String> {
        self.0.lock().unwrap().values.get(name).cloned()
    }

    pub fn is_down(&self, down: bool) {
        self.0.lock().unwrap().down = down;
    }

    pub fn fail_swaps(&self, times: usize) {
        self.0.lock().unwrap().failing_swaps = times;
    }

    pub fn swaps(&self) -> usize {
        self.0.lock().unwrap().swaps
    }

    pub fn names(&self) -> Vec<String> {
        self.0.lock().unwrap().values.keys().cloned().collect()
    }
}

#[async_trait::async_trait]
impl Vault for MemoryVault {
    async fn read(&self, reference: &str) -> Result<Option<Secret>, Trouble> {
        let shelf = self.0.lock().unwrap();
        if shelf.down {
            return Err(Trouble::SecretsUnavailable);
        }
        let name = reference.strip_prefix("secret://").unwrap();
        Ok(shelf
            .values
            .get(name)
            .map(|value| Secret::new(value.as_str())))
    }

    async fn swap(
        &self,
        name: &str,
        expected: Option<&Secret>,
        value: &Secret,
    ) -> Result<bool, Trouble> {
        let mut shelf = self.0.lock().unwrap();
        if shelf.down {
            return Err(Trouble::SecretsUnavailable);
        }
        if shelf.failing_swaps > 0 {
            shelf.failing_swaps -= 1;
            return Err(Trouble::SecretsUnavailable);
        }
        if shelf.values.get(name).map(String::as_str) != expected.map(Secret::expose) {
            return Ok(false);
        }
        shelf.swaps += 1;
        shelf
            .values
            .insert(name.to_owned(), value.expose().to_owned());
        Ok(true)
    }

    async fn delete(&self, name: &str) -> Result<(), Trouble> {
        let mut shelf = self.0.lock().unwrap();
        if shelf.down {
            return Err(Trouble::SecretsUnavailable);
        }
        shelf.values.remove(name);
        Ok(())
    }
}

/// The worker with a provider and a vault. Its settings: the token `mail` with a sign-in, read by `email`, and `net`
/// without a person, read by `tailscale`.
pub struct World {
    pub provider: StandIn,
    pub vault: Arc<MemoryVault>,
    pub live: Arc<Live>,
    pub worker: Arc<Worker>,
    changed: Arc<Mutex<Vec<String>>>,
}

pub fn settings(provider: &str) -> Value {
    json!({
        "providers": {
            "google": { "issuer": provider, "client_id": "app", "client_secret": "secret://APP" },
            "machine": {
                "token_url": format!("{provider}/token"),
                "client_id": "app",
                "client_secret": "secret://APP",
                "grant": "client_credentials"
            }
        },
        "tokens": {
            "mail": { "provider": "google", "scopes": ["mail", "files"], "readers": ["email"] },
            "net": { "provider": "machine", "scopes": ["read"], "readers": ["tailscale"] }
        }
    })
}

impl World {
    pub async fn new() -> Self {
        Self::with(StandIn::start().await).await
    }

    pub async fn with(provider: StandIn) -> Self {
        Self::patient(provider, Duration::from_secs(10)).await
    }

    /// Waits so long for the provider.
    pub async fn patient(provider: StandIn, timeout: Duration) -> Self {
        let vault = Arc::new(MemoryVault::default());
        vault.put("APP", APP_SECRET);
        let live = Arc::new(Live::default());
        live.apply(&settings(&provider.uri()));
        assert_eq!(live.problem(), None);
        let changed = Arc::new(Mutex::new(Vec::new()));
        let heard = changed.clone();
        let worker = Worker::new(
            live.clone(),
            vault.clone(),
            ProviderClient::new(timeout),
            Arc::new(move |token: &str| heard.lock().unwrap().push(token.to_owned())),
        );
        Self {
            provider,
            vault,
            live,
            worker,
            changed,
        }
    }

    /// The tokens `oauth::on-changed` was called for.
    pub fn changed(&self) -> Vec<String> {
        self.changed.lock().unwrap().clone()
    }

    /// Puts a sign-in for `mail` into the vault whose access token ends in so many seconds.
    pub fn signed_in(&self, access: &str, refresh: Option<&str>, ends_in: i64) {
        let settings = self.live.get();
        let token = settings.token("mail").unwrap();
        let held = Held {
            access_token: Secret::new(access),
            refresh_token: refresh.map(Secret::new),
            expires_at: Some(unix_now() + ends_in),
            rights: vec!["mail".into(), "files".into()],
            worked_at: unix_now(),
            id_token: None,
            first_id_token: None,
            gives_no_id_token: false,
        };
        let text = Record::new(token, held).text();
        self.vault.put(&secret_name("mail"), text.expose());
    }

    /// What the vault holds for `mail`.
    pub fn stored(&self) -> Option<Value> {
        let text = self.vault.has(&secret_name("mail"))?;
        Some(serde_json::from_str(&text).unwrap())
    }

    /// The access token `email` gets for `mail`, or the code it is refused with.
    pub async fn mail(&self) -> Result<String, &'static str> {
        match self.worker.token_for("email", "mail").await {
            Ok(access) => Ok(access.expect("a token").token.expose().to_owned()),
            Err(error) => Err(error.code),
        }
    }
}

/// One browser, with its cookies.
#[derive(Default)]
pub struct Browser {
    cookies: BTreeMap<String, String>,
}

impl Browser {
    fn keep(&mut self, reply: &HttpReply) {
        let Some(cookie) = reply.headers.get("set-cookie") else {
            return;
        };
        let (name, value) = cookie.split(';').next().unwrap().split_once('=').unwrap();
        match cookie.contains("Max-Age=0") {
            true => self.cookies.remove(name),
            false => self.cookies.insert(name.to_owned(), value.to_owned()),
        };
    }

    fn header(&self) -> Secret {
        let pairs: Vec<String> = self
            .cookies
            .iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect();
        Secret::new(pairs.join("; "))
    }

    /// Opens the address of a sign-in. The provider's address it leads to, if it does: at once, or by the page's link.
    pub fn open(&mut self, worker: &Worker, url: &str) -> Option<Url> {
        let link = url.rsplit('/').next().unwrap();
        let reply = worker.open(link);
        self.keep(&reply);
        if let Some(place) = reply.headers.get("location") {
            return Some(Url::parse(place).unwrap());
        }
        let link = reply.body.split("href=\"").nth(1)?.split('"').next()?;
        Some(Url::parse(&link.replace("&amp;", "&")).unwrap())
    }

    /// Comes back from the provider at `google`'s address with this query. The page.
    pub async fn come_back(&mut self, worker: &Arc<Worker>, query: &[(&str, &str)]) -> String {
        self.come_back_to(worker, "google", query).await
    }

    /// The same for another provider of the settings.
    pub async fn come_back_to(
        &mut self,
        worker: &Arc<Worker>,
        provider: &str,
        query: &[(&str, &str)],
    ) -> String {
        let query = query
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect();
        let reply = worker.come_back(provider, query, &self.header()).await;
        self.keep(&reply);
        assert_eq!(reply.status_code, 200);
        reply.body
    }
}

/// The value of `name` in an address.
pub fn part(url: &Url, name: &str) -> String {
    url.query_pairs()
        .find(|(own, _)| own == name)
        .map(|(_, value)| value.into_owned())
        .unwrap_or_else(|| panic!("no {name} in the address"))
}
