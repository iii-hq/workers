//! `github::relay::*`: lets Git on this computer fetch one repository with
//! this worker's login, without Git getting to know it.
//!
//! A relay is a port on 127.0.0.1 that takes the two requests a fetch is made
//! of, for one repository, and sends its own to GitHub with the login added.
//! It opens for whoever has a secret that the `ide` worker made and of which
//! only the SHA-256 comes here, so that no trace of a call can open it.

#[cfg(test)]
mod answer_tests;
mod door;
#[cfg(test)]
mod door_tests;
#[cfg(test)]
mod engine_tests;
mod login;
mod relays;
mod sieve;
#[cfg(test)]
mod testing;
#[cfg(test)]
mod tests;
mod upstream;

use std::sync::Arc;
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient, InvocationCtx, RegisterFunction, current_invocation};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub use relays::Relays;

use crate::configuration::ConfigCell;
use crate::gh::GhError;
use crate::repo::Repo;
use crate::token::{self, Token};
use upstream::Upstream;

pub const OPEN_ID: &str = "github::relay::open";
pub const CLOSE_ID: &str = "github::relay::close";

/// The one worker that may ask.
const IDE: &str = "ide";
/// The engine's name for the namespace of a worker that names none.
const DEFAULT: &str = "default";
const GITHUB: &str = "github.com";
/// A relay nothing was heard of for so long closes by itself.
const SILENCE: Duration = Duration::from_secs(120);

#[derive(Debug, Deserialize, JsonSchema)]
pub struct OpenRequest {
    /// `owner/name` on github.com.
    pub repository: Repo,
    /// The SHA-256 of the secret, as 64 hexadecimal digits. The secret itself
    /// is not sent.
    pub secret_sha256: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct OpenResponse {
    /// For `github::relay::close`.
    pub id: String,
    /// On 127.0.0.1 of the computer this worker runs on.
    pub port: u16,
    pub repository: Repository,
    /// The name of the account it is fetched with.
    pub login: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Repository {
    /// GitHub's number for it, which stays when it gets another name.
    pub id: u64,
    /// `owner/name` as it is now.
    pub full_name: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CloseRequest {
    pub id: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct CloseResponse {
    /// `false` when it was closed before.
    pub closed: bool,
}

/// Registers both functions. The relays are to be closed when the worker
/// ends.
pub fn register(iii: &IIIClient, cell: &ConfigCell) -> Arc<Relays> {
    register_with(iii, cell, Relays::new(Upstream::github(), SILENCE))
}

fn register_with(iii: &IIIClient, cell: &ConfigCell, relays: Relays) -> Arc<Relays> {
    let relays = Arc::new(relays);
    let internal = json!({ "internal": true });
    let (own, cell, client) = (relays.clone(), cell.clone(), iii.clone());
    iii.register_function(
        OPEN_ID,
        RegisterFunction::new_async(move |request: OpenRequest| {
            let (relays, cell, iii) = (own.clone(), cell.clone(), client.clone());
            async move {
                only_ide(&iii).await?;
                let configured = cell.read().await.token.clone();
                let token = token::installed().token(&configured).await?;
                let server = std::env::var("GH_HOST").unwrap_or_default();
                let opened = open(&relays, &request, &token, &server).await;
                opened.map_err(Error::from)
            }
        })
        .description(
            "Internal, for the ide worker of the same namespace alone: open a port on 127.0.0.1 through which Git \
             fetches one repository of github.com with this worker's login, without getting to \
             know it. Returns { id, port, repository: { id, full_name }, login }. It closes with \
             github::relay::close, after two minutes of silence, and when this worker ends. \
             `no_own_login`: the worker has no token of its own, and nothing was opened.",
        )
        .metadata(internal.clone()),
    );
    let (own, client) = (relays.clone(), iii.clone());
    iii.register_function(
        CLOSE_ID,
        RegisterFunction::new_async(move |request: CloseRequest| {
            let (relays, iii) = (own.clone(), client.clone());
            async move {
                only_ide(&iii).await?;
                let closed = relays.close(&request.id).await;
                Ok::<_, Error>(CloseResponse { closed })
            }
        })
        .description(
            "Internal, for the ide worker alone: close a relay. Once it answers, nothing listens \
             any more. Returns { closed }.",
        )
        .metadata(internal),
    );
    relays
}

/// By the name and the namespace under which the engine knows the caller: a
/// name is there once in each namespace, and only the `ide` of this worker's
/// own one counts. What a call says of itself is not looked at, and without an
/// answer nobody is let in.
async fn only_ide(iii: &IIIClient) -> Result<(), GhError> {
    let refused = || {
        GhError::new(
            "not_for_this_caller",
            "only the ide worker may ask for this",
        )
    };
    let id = caller(current_invocation().as_ref()).ok_or_else(refused)?;
    let workers = iii.call(CallRequest {
        function_id: "engine::workers::list".into(),
        payload: json!({}),
        action: None,
        timeout_ms: Some(5_000),
    });
    let workers = workers.await.map_err(|_| refused())?;
    let own = iii.namespace();
    match is_ide(&workers, &id, own.as_deref().unwrap_or(DEFAULT)) {
        true => Ok(()),
        false => Err(refused()),
    }
}

/// The number the engine gave the caller's connection. An observer's call has
/// none: what it hands on was not sent by whoever is named.
fn caller(call: Option<&InvocationCtx>) -> Option<String> {
    let direct = call.filter(|call| call.activation.is_none())?;
    direct.caller.as_ref()?.worker_id.clone()
}

fn is_ide(workers: &Value, id: &str, namespace: &str) -> bool {
    let mut all = workers["workers"].as_array().into_iter().flatten();
    all.find(|worker| worker["id"] == id)
        .is_some_and(|worker| worker["name"] == IDE && worker["namespace"] == namespace)
}

async fn open(
    relays: &Relays,
    request: &OpenRequest,
    token: &Token,
    server: &str,
) -> Result<OpenResponse, GhError> {
    let mut hash = [0; 32];
    let text = &request.secret_sha256;
    if hex::decode_to_slice(text, &mut hash).is_err() {
        return Err(GhError::new(
            "invalid_secret",
            "secret_sha256 has to be 64 hexadecimal digits",
        ));
    }
    // gh gives its token to the server that is set there.
    let here = |host: &str| host.is_empty() || host.eq_ignore_ascii_case(GITHUB);
    if !here(server) || !here(request.repository.parts().0.unwrap_or_default()) {
        return Err(GhError::new(
            "only_github_com",
            "only repositories of github.com can be fetched with this worker's login",
        ));
    }
    let Token::Value(token) = token else {
        return Err(GhError::new(
            "no_own_login",
            "the github worker has no token of its own: gh uses the login of this computer",
        ));
    };
    let opened = relays.open(&request.repository, hash, token).await?;
    Ok(OpenResponse {
        id: opened.id,
        port: opened.port,
        repository: Repository {
            id: opened.about.id,
            full_name: opened.about.full_name,
        },
        login: opened.about.login,
    })
}
