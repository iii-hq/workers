//! Expo's own interface, as far as cloud simulators need it: the five
//! operations T3 Code sends, over GraphQL.
//!
//! The token pays for every session. It goes to this one address only, and no
//! redirect is followed.

use std::time::Duration;

use reqwest::{Client, StatusCode, redirect};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use url::{Host, Url};

use crate::models::Platform;
use crate::source::{Failure, Token};

mod answers;

use answers::{ActiveData, Answer, Changed, Created, SessionData, Stopped, ViewerData};

/// Not a setting, and no environment variable changes it.
pub const ADDRESS: &str = "https://api.expo.dev/graphql";
const TIMEOUT: Duration = Duration::from_secs(30);
/// More than a hundred projects for each of many accounts.
const LONGEST_ANSWER: usize = 4 * 1024 * 1024;
/// How much of Expo's own reason is passed on.
const LONGEST_REASON: usize = 300;
/// The program Expo runs beside the simulator, in the version T3 Code has
/// tried. Expo wants to be told one; this worker doesn't talk to it.
const AGENT_DEVICE: &str = "0.22.0";

const VIEWER: &str = "query IiiExpoViewer { meActor { __typename ... on UserActor { username } ... on Robot { firstName } accounts { name appsPaginated(first: 100) { edges { node { id fullName } } } } } }";
const CREATE: &str = "mutation IiiCreateSimulatorSession($input: CreateDeviceRunSessionInput!) { deviceRunSession { createDeviceRunSession(deviceRunSessionInput: $input) { id } } }";
const SESSION: &str = "query IiiSimulatorSession($id: ID!) { deviceRunSessions { byId(deviceRunSessionId: $id) { id status remoteConfig { __typename ... on AgentDeviceRunSessionRemoteConfig { webPreviewToken previewApiUrl } } } } }";
const ACTIVE: &str = "query IiiActiveSimulatorSessions($appId: String!, $filter: DeviceRunSessionFilterInput) { app { byId(appId: $appId) { deviceRunSessionsPaginated(first: 50, filter: $filter) { edges { node { id name } } } } } }";
const STOP: &str = "mutation IiiStopSimulatorSession($id: ID!) { deviceRunSession { ensureDeviceRunSessionStopped(deviceRunSessionId: $id) { id status } } }";

/// Why Expo didn't do it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// Expo answered and said no, so nothing was done. Otherwise it may have
    /// been, whatever came back.
    pub for_sure: bool,
    /// In words, with Expo's own reason where it gave one.
    pub why: String,
}

impl From<Refusal> for Failure {
    fn from(refusal: Refusal) -> Self {
        // Never `NoToken`: a session runs on when its token is refused.
        if refusal.for_sure {
            Self::Other(refusal.why)
        } else {
            Self::Unreachable(refusal.why)
        }
    }
}

/// What a session is to be.
pub struct Wish<'a> {
    pub project: &'a str,
    pub platform: Platform,
    pub name: &'a str,
    pub max_minutes: u32,
    pub idle_minutes: u32,
}

/// Where the screen of a session is, and what opens it.
#[derive(Debug, Clone)]
pub struct Screen {
    pub address: String,
    pub token: Token,
}

#[derive(Debug, Clone)]
pub enum Session {
    /// In Expo's line.
    Queued,
    /// The simulator is being started.
    Starting,
    /// `None`: Expo gave no way to its screen.
    Running(Option<Screen>),
    Over,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Active {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub name: String,
    /// Id and name.
    pub projects: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Viewer {
    pub name: String,
    pub accounts: Vec<Account>,
}

pub struct ExpoApi {
    http: Client,
    address: Url,
    token: Token,
}

/// Whether Expo is done with a session of this status.
fn is_over(status: &str) -> bool {
    matches!(status, "STOPPED" | "ERRORED")
}

impl ExpoApi {
    /// `address` is [`ADDRESS`], but for tests.
    pub fn new(address: &Url, token: Token) -> Result<Self, String> {
        // Anything else, a pasted line break for one, is no token.
        let secret = token.expose();
        if secret.is_empty() || !secret.bytes().all(|b| (0x21..=0x7e).contains(&b)) {
            return Err("that is no Expo access token; store another one".into());
        }
        let mut http = Client::builder()
            .redirect(redirect::Policy::none())
            .timeout(TIMEOUT);
        // Only a stand-in is on this same machine.
        if matches!(address.host(), Some(Host::Ipv4(ip)) if ip.is_loopback()) {
            http = http.no_proxy();
        }
        Ok(Self {
            http: http.build().map_err(|_| "no HTTP client".to_string())?,
            address: address.clone(),
            token,
        })
    }

    pub fn has(&self, token: &Token) -> bool {
        self.token == *token
    }

    pub fn is_same(&self, other: &Self) -> bool {
        self.has(&other.token)
    }

    /// The only place the token leaves this worker from.
    async fn call<T: DeserializeOwned>(
        &self,
        what: &str,
        query: &str,
        variables: Value,
    ) -> Result<T, Refusal> {
        let no = |for_sure, why: &str| Refusal {
            for_sure,
            why: format!("Expo could not {what}: {}", self.clean(why)),
        };
        let request = self
            .http
            .post(self.address.clone())
            .bearer_auth(self.token.expose())
            .json(&json!({ "query": query, "variables": variables }));
        let unreachable = |_| no(false, "it can't be reached; try again in a moment");
        let mut answer = request.send().await.map_err(unreachable)?;
        let status = answer.status();
        let mut bytes = Vec::new();
        while let Some(piece) = answer.chunk().await.map_err(unreachable)? {
            bytes.extend_from_slice(&piece);
            if bytes.len() > LONGEST_ANSWER {
                return Err(no(false, "it answered more than this worker reads"));
            }
        }
        if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
            let why = format!("the access token was refused (HTTP {})", status.as_u16());
            return Err(no(true, &why));
        }
        let said: Option<Answer> = serde_json::from_slice(&bytes).ok();
        if let Some(said) = said.as_ref().filter(|said| !said.errors.is_empty()) {
            let reasons: Vec<&str> = said.errors.iter().map(|e| e.message.as_str()).collect();
            let for_sure = said.is_refusal() && !status.is_server_error();
            return Err(no(for_sure, &reasons.join("; ")));
        }
        if !status.is_success() {
            let why = format!("it answered HTTP {}", status.as_u16());
            return Err(no(status.is_client_error(), &why));
        }
        said.and_then(|said| serde_json::from_value(said.data?).ok())
            .ok_or_else(|| no(false, "it answered something this worker can't read"))
    }

    /// Expo's reason is what the person acts on. Nothing promises that it never
    /// repeats the request, so the token is cut out of it.
    fn clean(&self, why: &str) -> String {
        let why = why.replace(self.token.expose(), "[token]");
        let why = why.chars().map(|c| if c.is_control() { ' ' } else { c });
        why.take(LONGEST_REASON).collect()
    }

    /// Who is signed in, and the projects sessions can run under.
    pub async fn viewer(&self) -> Result<Viewer, Refusal> {
        let what = "say who is signed in";
        let said: ViewerData = self.call(what, VIEWER, json!({})).await?;
        let actor = said.me_actor.ok_or_else(|| Refusal {
            for_sure: true,
            why: format!("Expo could not {what}: nobody is, with this access token"),
        })?;
        let accounts = actor.accounts.into_iter().map(|account| Account {
            name: account.name,
            projects: (account.apps_paginated.edges.into_iter())
                .map(|edge| (edge.node.id, edge.node.full_name))
                .collect(),
        });
        Ok(Viewer {
            accounts: accounts.collect(),
            name: (actor.username.or(actor.first_name)).unwrap_or(actor.typename),
        })
    }

    /// Start a session. From here on it costs money.
    pub async fn create(&self, wish: &Wish<'_>) -> Result<String, Refusal> {
        let input = json!({
            "appId": wish.project,
            "platform": match wish.platform {
                Platform::Ios => "IOS",
                Platform::Android => "ANDROID",
            },
            "type": "AGENT_DEVICE",
            "packageVersion": AGENT_DEVICE,
            "name": wish.name,
            "maxRunTimeMinutes": wish.max_minutes,
            "maxIdleTimeMinutes": wish.idle_minutes,
            // Without one, Expo doesn't say where the screen is.
            "corsOrigins": ["http://localhost"],
        });
        let made: Changed<Created> = self
            .call("start a simulator", CREATE, json!({ "input": input }))
            .await?;
        Ok(made.device_run_session.create_device_run_session.id)
    }

    pub async fn session(&self, id: &str) -> Result<Session, Refusal> {
        let said: SessionData = self
            .call("say how a simulator is", SESSION, json!({ "id": id }))
            .await?;
        let session = said.device_run_sessions.by_id;
        let status = session.status.as_str();
        Ok(match (status, session.remote_config) {
            _ if is_over(status) => Session::Over,
            ("NEW" | "QUEUED", _) => Session::Queued,
            ("IN_PROGRESS", Some(config)) => {
                let screen = config.preview_api_url.zip(config.web_preview_token);
                Session::Running(screen.map(|(address, token)| Screen {
                    // It holds the token a second time, after the `?`.
                    address: address.split(['?', '#']).next().unwrap_or_default().into(),
                    token: Token::new(token),
                }))
            }
            _ => Session::Starting,
        })
    }

    /// The sessions of a project that run or are to run, whoever started them.
    pub async fn active(&self, project: &str) -> Result<Vec<Active>, Refusal> {
        let statuses = ["NEW", "QUEUED", "STARTING", "IN_PROGRESS"];
        let which = json!({ "appId": project, "filter": { "statuses": statuses } });
        let said: ActiveData = self.call("list its simulators", ACTIVE, which).await?;
        let edges = said.app.by_id.device_run_sessions_paginated.edges;
        let named = edges.into_iter().filter_map(|edge| {
            let name = edge.node.name?;
            let id = edge.node.id;
            Some(Active { id, name })
        });
        Ok(named.collect())
    }

    /// Stop a session. True once Expo says that it is over.
    pub async fn stop(&self, id: &str) -> Result<bool, Refusal> {
        let said: Changed<Stopped> = self
            .call("stop a simulator", STOP, json!({ "id": id }))
            .await?;
        let session = said.device_run_session.ensure_device_run_session_stopped;
        Ok(is_over(&session.status))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_that_is_none_is_refused_without_repeating_it() {
        let address = Url::parse(ADDRESS).unwrap();
        for bad in ["", "••••", "one two", "a\nb"] {
            let why = ExpoApi::new(&address, Token::new(bad.into()))
                .map(|_| ())
                .unwrap_err();
            assert!(bad.is_empty() || !why.contains(bad), "{why}");
        }
        assert!(ExpoApi::new(&address, Token::new(" expo_x-1 ".into())).is_ok());
    }

    #[test]
    fn a_reason_is_short_and_without_the_token() {
        let address = Url::parse(ADDRESS).unwrap();
        let api = ExpoApi::new(&address, Token::new("expo-secret".into())).unwrap();
        let why = api.clean(&format!("Bearer expo-secret\nis {}", "x".repeat(900)));
        assert!(why.starts_with("Bearer [token] is xxx"), "{why}");
        assert_eq!(why.chars().count(), LONGEST_REASON);
    }
}
