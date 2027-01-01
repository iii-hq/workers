//! GitHub, as a relay asks it. Every address is written here: nothing of a
//! request chooses one.

use std::time::Duration;

use reqwest::header::{
    ACCEPT, AUTHORIZATION, CONTENT_ENCODING, CONTENT_LENGTH, CONTENT_TYPE, HeaderValue,
};
use reqwest::{Client, Response, redirect};
use serde_json::{Value, json};

use super::login::Login;
use crate::gh::GhError;
use crate::repo::Repo;

const QUESTION: &str = "query($owner: String!, $name: String!) { viewer { login } \
                        repository(owner: $owner, name: $name) { databaseId nameWithOwner } }";
/// So much of its answer to that is read.
const ANSWER: usize = 64 * 1024;
const ASKING: Duration = Duration::from_secs(20);

pub(super) struct Upstream {
    client: Client,
    git: String,
    api: String,
}

/// What GitHub says about a repository, and about who asks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct About {
    pub id: u64,
    /// Another one than was asked for when it was renamed.
    pub full_name: String,
    pub login: String,
}

/// One of the two requests a fetch is made of.
pub(super) enum Ask {
    Refs,
    Pack {
        body: reqwest::Body,
        /// When Git said how long it is.
        length: Option<u64>,
        /// Git packs a long list of what it wants.
        gzip: bool,
    },
}

impl Ask {
    /// For the log.
    pub fn what(&self) -> &'static str {
        match self {
            Self::Refs => "branches and tags",
            Self::Pack { .. } => "commits",
        }
    }

    /// What GitHub answers with, and nothing else is passed on.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Refs => "application/x-git-upload-pack-advertisement",
            Self::Pack { .. } => "application/x-git-upload-pack-result",
        }
    }
}

impl Upstream {
    pub fn github() -> Self {
        Self {
            client: client(true),
            git: "https://github.com".into(),
            api: "https://api.github.com/graphql".into(),
        }
    }

    /// A server of this computer in GitHub's place. No setting and no call
    /// leads here.
    #[cfg(test)]
    pub fn made_up(address: &str) -> Self {
        Self {
            client: client(false),
            git: address.to_string(),
            api: format!("{address}/graphql"),
        }
    }

    pub async fn about(&self, login: &Login, repo: &Repo) -> Result<About, GhError> {
        let asked = tokio::time::timeout(ASKING, self.ask_about(login, repo)).await;
        asked.unwrap_or_else(|_| Err(offline()))
    }

    async fn ask_about(&self, login: &Login, repo: &Repo) -> Result<About, GhError> {
        let (_, owner, name) = repo.parts();
        let question = json!({
            "query": QUESTION,
            "variables": { "owner": owner, "name": name },
        });
        let sign_in = login.for_the_api().ok_or_else(bad_token)?;
        let request = self
            .client
            .post(&self.api)
            .header(AUTHORIZATION, sign_in)
            .header(CONTENT_TYPE, "application/json")
            .body(question.to_string());
        let mut answer = request.send().await.map_err(|_| offline())?;
        match answer.status().as_u16() {
            200 => {}
            401 => return Err(bad_token()),
            403 => return Err(forbidden()),
            429 => return Err(GhError::new("rate_limited", "GitHub asks to wait")),
            _ => return Err(odd()),
        }
        let mut text = Vec::new();
        while let Some(bytes) = answer.chunk().await.map_err(|_| offline())? {
            text.extend_from_slice(&bytes);
            if text.len() > ANSWER {
                return Err(odd());
            }
        }
        let answer: Value = serde_json::from_slice(&text).map_err(|_| odd())?;
        read(&answer, login)
    }

    pub async fn send(
        &self,
        login: &Login,
        full_name: &str,
        version: Option<&'static str>,
        ask: Ask,
    ) -> Option<Response> {
        let there = format!("{}/{full_name}.git", self.git);
        let kind = ask.kind();
        let mut request = match ask {
            Ask::Refs => self
                .client
                .get(format!("{there}/info/refs?service=git-upload-pack")),
            Ask::Pack { body, length, gzip } => {
                let mut request = self
                    .client
                    .post(format!("{there}/git-upload-pack"))
                    .header(CONTENT_TYPE, "application/x-git-upload-pack-request")
                    .body(body);
                if let Some(length) = length {
                    request = request.header(CONTENT_LENGTH, length);
                }
                if gzip {
                    request = request.header(CONTENT_ENCODING, "gzip");
                }
                request
            }
        };
        if let Some(version) = version {
            request = request.header("git-protocol", HeaderValue::from_static(version));
        }
        let request = request
            .header(ACCEPT, kind)
            .header(AUTHORIZATION, login.for_git()?);
        // Why it failed is not said: the text would hold the address.
        request.send().await.ok()
    }
}

fn client(https_only: bool) -> Client {
    Client::builder()
        .https_only(https_only)
        // The login goes nowhere but to the address written here.
        .redirect(redirect::Policy::none())
        .no_proxy()
        .referer(false)
        // What Git gets is what GitHub sent.
        .no_gzip()
        .no_brotli()
        .no_zstd()
        .no_deflate()
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(super::SILENCE)
        // GitHub answers Git's requests to what calls itself so.
        .user_agent(concat!("git/iii-github-", env!("CARGO_PKG_VERSION")))
        .build()
        .expect("a client without a certificate of its own builds")
}

fn read(answer: &Value, login: &Login) -> Result<About, GhError> {
    let repository = &answer["data"]["repository"];
    if repository.is_null() {
        let kinds = answer["errors"].as_array().into_iter().flatten();
        let mut kinds = kinds.filter_map(|error| error["type"].as_str());
        return Err(match kinds.next() {
            Some("NOT_FOUND") => GhError::new(
                "not_found",
                "GitHub has no such repository, or not for this account",
            ),
            Some("FORBIDDEN" | "INSUFFICIENT_SCOPES") => forbidden(),
            _ => odd(),
        });
    }
    let text = |value: &Value| value.as_str().map(str::to_string);
    let about = About {
        id: repository["databaseId"].as_u64().ok_or_else(odd)?,
        full_name: text(&repository["nameWithOwner"]).ok_or_else(odd)?,
        login: text(&answer["data"]["viewer"]["login"]).ok_or_else(odd)?,
    };
    // One becomes part of an address, and both are shown.
    let name = about.full_name.parse::<Repo>();
    let a_name = name.is_ok_and(|name| name.parts().0.is_none());
    let a_login = (1..=100).contains(&about.login.len())
        && (about.login.bytes()).all(|b| b.is_ascii_alphanumeric() || b"-_[]".contains(&b));
    let ours = login.is_in(about.full_name.as_bytes()) || login.is_in(about.login.as_bytes());
    if a_name && a_login && !ours {
        Ok(about)
    } else {
        Err(odd())
    }
}

pub(super) fn bad_token() -> GhError {
    GhError::new(
        "bad_token",
        "GitHub does not take the github worker's token",
    )
}

fn forbidden() -> GhError {
    GhError::new(
        "forbidden",
        "GitHub does not let this account in: it may lack a right, or an organization wants the \
         token authorized first",
    )
}

fn offline() -> GhError {
    GhError::new("offline", "GitHub could not be reached")
}

fn odd() -> GhError {
    GhError::new("github_error", "GitHub did not answer as it should")
}
