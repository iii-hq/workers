//! A Simlock pool over its own HTTP interface, as far as this worker needs it:
//! who we are there, what it lends, and leases. Which device is lent to whom,
//! for how long, and what is deleted afterwards is the pool's alone.
//!
//! The token is as good as a login on the pool's computer. It goes to the
//! pool's address and nowhere else: no redirect is followed, plain HTTP is for
//! this machine only, and no error repeats what the pool wrote.

use std::fmt;
use std::time::Duration;

use reqwest::header::{self, HeaderValue};
use reqwest::{Client, RequestBuilder, Response, StatusCode, redirect};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::{self, client::IntoClientRequest};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};
use url::{Host, Url};

use crate::commands::{Do, complaint, exec};
use crate::models::{Catalog, Model, Platform, models};
use crate::output::{End, Output};

const TIMEOUT: Duration = Duration::from_secs(15);
const COMMAND_TIMEOUT: Duration = Duration::from_secs(60);
/// How long one question for a waiting request may take: the pool answers when
/// something changed, after a minute at the latest.
const LONGEST_WAIT: u64 = 50;

/// A lease lasts so long after it was renewed.
const LEASE_MS: u64 = 15 * 60 * 1_000;

/// A lease's input line.
pub type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// A secret that shows itself to nobody by accident.
#[derive(Clone, PartialEq, Eq)]
pub struct Token(String);

impl Token {
    pub fn new(secret: String) -> Self {
        Self(secret.trim().to_string())
    }
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Token(…)")
    }
}

/// Why something didn't work, in words for a person or an agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// The lease is over.
    LeaseEnded,
    /// The pool knows no such lease of ours: it is over, or a gateway that
    /// just started hasn't heard of it from its computer yet.
    Unknown,
    /// The pool doesn't know the token any more: nothing of ours is there.
    NoToken(String),
    /// It didn't answer. It may have done as it was asked all the same.
    Unreachable(String),
    Other(String),
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LeaseEnded => f.write_str("the pool ended this lease; open the device again"),
            Self::Unknown => f.write_str(
                "the pool doesn't know this device now; try again in a minute, or open another",
            ),
            Self::NoToken(why) | Self::Unreachable(why) | Self::Other(why) => f.write_str(why),
        }
    }
}

fn other(why: impl Into<String>) -> Failure {
    Failure::Other(why.into())
}

/// A lease as the pool tells it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Lease {
    pub id: String,
    pub platform: String,
    pub device: String,
    #[serde(default)]
    pub os: String,
    #[serde(default)]
    pub udid: Option<String>,
    /// What we called it: which chat it is for.
    #[serde(default)]
    pub label: Option<String>,
}

/// How far a wish for a device is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Progress {
    /// Waiting for a free device; the place in line, if the pool says so.
    Queued(Option<u32>),
    /// It is being made or started.
    Preparing,
    Granted(Lease),
    Failed(Failure),
    Cancelled,
}

pub struct Pool {
    http: Client,
    address: Url,
    /// What the person calls it.
    name: String,
    token: Token,
}

/// The pool's address, if the token may go there.
pub fn address(text: &str) -> Result<Url, String> {
    let url = Url::parse(text.trim())
        .map_err(|_| "the address is no URL, such as https://simlock.example.com".to_string())?;
    let here = match url.host() {
        Some(Host::Domain(name)) => name == "localhost",
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        None => return Err("the address names no computer".into()),
    };
    match url.scheme() {
        "https" => {}
        "http" if here => {}
        "http" => {
            return Err(
                "the address has to begin with https://: the token would cross the \
                        network in plain text"
                    .into(),
            );
        }
        _ => return Err("the address has to begin with https://".into()),
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("the address must not hold a name or password".into());
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err("the address must end after the computer's name and path".into());
    }
    Ok(url)
}

impl Pool {
    pub fn new(name: &str, url: &str, token: Token) -> Result<Self, String> {
        let address = address(url)?;
        let mut http = Client::builder()
            .redirect(redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10));
        // This same machine is asked directly.
        if address.scheme() == "http" {
            http = http.no_proxy();
        }
        let http = http.build().map_err(|_| "no HTTP client".to_string())?;
        Ok(Self {
            http,
            address,
            name: name.to_string(),
            token,
        })
    }

    /// `parts` one by one, so that an id can't lead to another route.
    fn route(&self, parts: &[&str]) -> Url {
        let mut url = self.address.clone();
        if let Ok(mut path) = url.path_segments_mut() {
            path.pop_if_empty().push("v1").extend(parts);
        }
        url
    }

    /// The only place the token leaves this worker from.
    async fn send(&self, request: RequestBuilder) -> Result<Response, Failure> {
        let request = request.bearer_auth(&self.token.0);
        request.send().await.map_err(|_| self.unreachable())
    }

    async fn call<T: DeserializeOwned>(&self, request: RequestBuilder) -> Result<T, Failure> {
        let answer = self.fine(self.send(request).await?).await?;
        // The line can break in the middle: the pool did it all the same.
        let bytes = answer.bytes().await.map_err(|_| self.unreachable())?;
        serde_json::from_slice(&bytes).map_err(|_| self.unreadable())
    }

    /// The answer, unless it is a refusal.
    async fn fine(&self, answer: Response) -> Result<Response, Failure> {
        let status = answer.status();
        if status.is_success() {
            return Ok(answer);
        }
        let refusal = answer.json::<Refusal>().await;
        let code = refusal.map(|r| r.error.code).unwrap_or_default();
        Err(self.refused(status, &code))
    }

    async fn get<T: DeserializeOwned>(&self, parts: &[&str]) -> Result<T, Failure> {
        self.call(self.http.get(self.route(parts)).timeout(TIMEOUT))
            .await
    }

    /// Run one of the fixed commands on a lease's device, and what it wrote.
    pub async fn exec(
        &self,
        lease: &str,
        platform: Platform,
        what: Do<'_>,
    ) -> Result<Vec<u8>, Failure> {
        let body = exec(platform, what).map_err(other)?;
        let url = self.route(&["leases", lease, "exec"]);
        let request = self.http.post(url).timeout(COMMAND_TIMEOUT).json(&body);
        let mut answer = self.fine(self.send(request).await?).await?;
        let mut output = Output::default();
        while output.end.is_none()
            && let Some(piece) = answer.chunk().await.map_err(|_| self.unreachable())?
        {
            output.push(&piece).map_err(other)?;
        }
        match output.end {
            Some(End::Exit(0)) => match complaint(platform, &output.stdout) {
                Some(why) => Err(other(why)),
                None => Ok(output.stdout),
            },
            Some(End::Stopped(code)) if code == "EXEC_LEASE_ENDED" => Err(Failure::LeaseEnded),
            // What it wrote can hold paths of the pool's computer.
            _ => Err(other(match what {
                Do::Launch(_) | Do::Terminate(_) => {
                    "no such app on this device, or it did not start"
                }
                Do::OpenUrl(_) => "no app on this device opens that address",
                Do::Screenshot | Do::Copy(_) => "the device did not answer; try again",
            })),
        }
    }

    /// A lease's picture as it changes: to be read piece by piece.
    pub async fn stream(&self, lease: &str) -> Result<Response, Failure> {
        // No limit on the whole: it lasts as long as somebody watches.
        let request = self.http.get(self.route(&["leases", lease, "stream"]));
        let answer = self.send(request).await?;
        // Without the route, the screen is off there.
        let off = answer.status() == StatusCode::NOT_FOUND;
        self.fine(answer).await.map_err(|failure| match failure {
            Failure::Other(_) if off => self.refused(StatusCode::NOT_FOUND, "STREAM_UNAVAILABLE"),
            failure => failure,
        })
    }

    /// Open a lease's input line. The token goes along as in [`Self::send`].
    pub async fn input(&self, lease: &str) -> Result<Socket, Failure> {
        let mut url = self.route(&["leases", lease, "input"]);
        let scheme = if url.scheme() == "https" { "wss" } else { "ws" };
        url.set_scheme(scheme).map_err(|()| self.unreachable())?;
        let mut request = url
            .as_str()
            .into_client_request()
            .map_err(|_| self.unreachable())?;
        let bearer = HeaderValue::try_from(format!("Bearer {}", self.token.0))
            .map_err(|_| other("the token has characters no token has"))?;
        request.headers_mut().insert(header::AUTHORIZATION, bearer);
        let opened = tokio::time::timeout(TIMEOUT, connect_async(request)).await;
        match opened {
            Ok(Ok((socket, _))) => Ok(socket),
            Ok(Err(tungstenite::Error::Http(answer))) => {
                let refusal = answer
                    .body()
                    .as_deref()
                    .and_then(|body| serde_json::from_slice::<Refusal>(body).ok());
                let code = refusal.map(|r| r.error.code);
                let status = StatusCode::from_u16(answer.status().as_u16()).unwrap_or_default();
                // Without a code, the route isn't there: input is off.
                let off = "INPUT_UNAVAILABLE".to_string();
                Err(self.refused(status, &code.unwrap_or(off)))
            }
            _ => Err(self.unreachable()),
        }
    }

    fn unreachable(&self) -> Failure {
        Failure::Unreachable(format!(
            "the pool '{}' can't be reached; check that it runs, and its address",
            self.name
        ))
    }

    fn unreadable(&self) -> Failure {
        other(format!(
            "the pool '{}' answered something this worker can't read; it needs Simlock 0.11.0 or \
             newer at that address",
            self.name
        ))
    }

    /// The pool's code in our words. Its own message can name other people's
    /// devices and leases, so it is never passed on.
    fn refused(&self, status: StatusCode, code: &str) -> Failure {
        let name = &self.name;
        other(match code {
            // Also what somebody else's lease answers.
            "UNKNOWN_LEASE" => return Failure::Unknown,
            "LEASE_ENDED" | "EXEC_LEASE_ENDED" => return Failure::LeaseEnded,
            "UNAUTHENTICATED" => {
                return Failure::NoToken(format!(
                    "the pool '{name}' doesn't know the token (any more); make a new one there"
                ));
            }
            // The proxy in front of a pool that is down.
            "" if status.is_server_error() => return self.unreachable(),
            "PASSTHROUGH_REFUSED" => format!(
                "the pool '{name}' doesn't allow that on its simulators; with \
                 ios.sandbox.enabled it takes no screenshots"
            ),
            "FORBIDDEN" => format!("the pool '{name}' doesn't allow that with this token"),
            "REQUESTER_ALREADY_LEASED" => format!(
                "the pool '{name}' lends this server no more devices at once; give one back, or \
                 raise lease.maxPerRequester there"
            ),
            "NO_CAPACITY" | "QUEUE_TIMEOUT" => {
                format!("the pool '{name}' has no free device now; try again later")
            }
            "RUNTIME_MISSING" => format!("the pool '{name}' doesn't have that version installed"),
            "UNKNOWN_MODEL" | "NO_DRIVER" => format!("the pool '{name}' has no such device"),
            "PROVISION_FAILED" => {
                format!("the pool '{name}' couldn't start the device; its log says why")
            }
            "WORKER_UNREACHABLE" => {
                return Failure::Unreachable(format!(
                    "the computer with this device isn't connected to the pool '{name}'; try \
                     again in a moment"
                ));
            }
            "STREAM_UNAVAILABLE" | "INPUT_UNAVAILABLE" => format!(
                "the pool '{name}' shows no screen or takes no input; turn on \
                 capabilities.stream.enabled and capabilities.input.enabled there"
            ),
            _ if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN => {
                format!("the pool '{name}' refused the token")
            }
            _ => format!("the pool '{name}' refused that (HTTP {})", status.as_u16()),
        })
    }

    /// Make sure that the token is an agent's. An operator's can end everybody's
    /// leases and change the pool: more than this worker should be able to do.
    pub async fn check_token(&self) -> Result<(), Failure> {
        #[derive(Deserialize)]
        struct Identity {
            role: String,
        }
        let who: Identity = self.get(&["identity"]).await?;
        if who.role != "agent" {
            return Err(other(
                "this token can do more than lend devices; make one with \
                 `simlock token create --role agent`",
            ));
        }
        Ok(())
    }

    /// The simulators and emulators the pool can lend.
    pub async fn models(&self) -> Result<Vec<Model>, Failure> {
        Ok(models(self.get::<Catalog>(&["catalog"]).await?))
    }

    /// Whether this is the token it works with.
    pub fn has(&self, token: &Token) -> bool {
        self.token == *token
    }

    /// Ask for a device. `name` is what its lease is to be called; asked twice
    /// with the same one, it is one wish.
    pub async fn ask(&self, model: &Model, name: &str) -> Result<String, Failure> {
        let wish = json!({
            "platform": model.platform.as_str(),
            "device": model.name,
            // Never the chat's name: whoever runs the pool would read it.
            "label": "iii",
            "leaseId": name,
            "ttlMs": LEASE_MS,
        });
        let request = self
            .http
            .post(self.route(&["lease-requests"]))
            .header("Idempotency-Key", name)
            .timeout(TIMEOUT)
            .json(&wish);
        let asked: Asked = self.call(request).await?;
        Ok(asked.request.id)
    }

    /// How far a wish is. Answers when something changed, or after a while.
    pub async fn progress(&self, request: &str, wait: bool) -> Result<Progress, Failure> {
        let mut url = self.route(&["lease-requests", request]);
        let seconds = if wait { LONGEST_WAIT } else { 0 };
        url.query_pairs_mut()
            .append_pair("wait", &seconds.to_string());
        let timeout = TIMEOUT + Duration::from_secs(seconds);
        let asked: Asked = self.call(self.http.get(url).timeout(timeout)).await?;
        let Request {
            state,
            queue_position,
            lease,
            error,
            ..
        } = asked.request;
        Ok(match (state.as_str(), lease) {
            ("granted", Some(lease)) => Progress::Granted(lease),
            ("granted", None) => return Err(self.unreadable()),
            ("queued", _) => Progress::Queued(queue_position),
            ("cancelled", _) => Progress::Cancelled,
            ("failed", _) => {
                let code = error.map(|e| e.code).unwrap_or_default();
                Progress::Failed(self.refused(StatusCode::INTERNAL_SERVER_ERROR, &code))
            }
            _ => Progress::Preparing,
        })
    }

    /// Stop waiting. False when the pool has begun with the device: then it has
    /// to be given back once it is there.
    pub async fn cancel(&self, request: &str) -> Result<bool, Failure> {
        let url = self.route(&["lease-requests", request]);
        let answer = self.send(self.http.delete(url).timeout(TIMEOUT)).await?;
        match answer.status() {
            StatusCode::CONFLICT => Ok(false),
            status if status.is_success() || status == StatusCode::NOT_FOUND => Ok(true),
            status => Err(self.refused(status, "")),
        }
    }

    /// Keep a lease for as long again as it was made for.
    pub async fn renew(&self, lease: &str) -> Result<(), Failure> {
        let url = self.route(&["leases", lease, "renew"]);
        let request = self.http.post(url).timeout(TIMEOUT);
        self.call::<Value>(request).await.map(|_| ())
    }

    /// Give a device back.
    pub async fn release(&self, lease: &str) -> Result<(), Failure> {
        let url = self.route(&["leases", lease]);
        let request = self.http.delete(url).timeout(TIMEOUT);
        self.call::<Value>(request).await.map(|_| ())
    }

    /// The ids of the leases this token holds: after a restart, those of before.
    pub async fn held(&self) -> Result<Vec<String>, Failure> {
        #[derive(Deserialize)]
        struct Leases {
            leases: Vec<Id>,
        }
        #[derive(Deserialize)]
        struct Id {
            id: String,
        }
        let held: Leases = self.get(&["leases"]).await?;
        Ok(held.leases.into_iter().map(|lease| lease.id).collect())
    }

    pub async fn lease(&self, id: &str) -> Result<Lease, Failure> {
        #[derive(Deserialize)]
        struct One {
            lease: Lease,
        }
        let one: One = self.get(&["leases", id]).await?;
        Ok(one.lease)
    }
}

#[derive(Deserialize)]
struct Refusal {
    error: Coded,
}

#[derive(Deserialize)]
struct Coded {
    code: String,
}

#[derive(Deserialize)]
struct Asked {
    request: Request,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Request {
    id: String,
    state: String,
    queue_position: Option<u32>,
    lease: Option<Lease>,
    error: Option<Coded>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_token_goes_over_https_or_stays_on_this_machine() {
        for fine in [
            "https://simlock.example.com",
            " https://example.com/pool/ ",
            "http://127.0.0.1:4700",
            "http://localhost:4700",
            "http://[::1]:4700",
        ] {
            assert!(address(fine).is_ok(), "{fine}");
        }
        for bad in [
            "http://simlock.example.com",
            "http://192.168.1.4:4700",
            "http://localhost.example.com",
            "http://127.0.0.1.example.com",
            "https://me:secret@example.com",
            "https://example.com/?token=x",
            "ftp://example.com",
            "file:///etc/passwd",
            "simlock.example.com",
            "",
        ] {
            assert!(address(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn an_id_can_not_lead_to_another_route() {
        let token = Token::new("t".into());
        let pool = Pool::new("Mac", "https://example.com/pool/", token).unwrap();
        assert_eq!(
            pool.route(&["leases", "w1.lse_3", "renew"]).as_str(),
            "https://example.com/pool/v1/leases/w1.lse_3/renew"
        );
        let url = pool.route(&["leases", "../tokens?role=operator#"]);
        assert_eq!(url.query(), None);
        assert_eq!(url.path(), "/pool/v1/leases/..%2Ftokens%3Frole=operator%23");
    }

    #[test]
    fn a_token_is_not_printed() {
        let token = Token::new(" slk_secret\n".into());
        assert_eq!(token.0, "slk_secret");
        assert!(!format!("{token:?}").contains("slk"));
    }
}
