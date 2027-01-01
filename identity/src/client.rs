//! The teams this machine joined: `<data_path>/servers.json`, with this
//! machine's token of each in the secrets worker, and one call at a time to a
//! server for what is about the team itself. The workers that serve a team
//! (a board, a chat) make their own connection, with [`token`].

use std::collections::{BTreeSet, HashMap};
use std::net::IpAddr;
use std::time::Duration;

use iii_helpers::observability::OtelConfig;
use iii_sdk::errors::Error;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{CallRequest, IIIClient, InitOptions, WorkerIdentityMode, register_worker};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::door;
use crate::provider::{self, Token, UNAVAILABLE, coded};
use crate::team::{INVITE, is_code, is_like_a_code};

/// This machine is not on that team, or not any more.
pub const NOT_JOINED: &str = "NOT_JOINED";

/// The secrets worker of this machine cannot keep a token: the person has to
/// repair or add it.
pub const CANNOT_KEEP: &str = "CANNOT_KEEP_TOKEN";

const REGISTER_WAIT: Duration = Duration::from_secs(10);
const CALL_TIMEOUT_MS: u64 = 15_000;
const SECRET_TIMEOUT_MS: u64 = 10_000;

/* ── addresses ────────────────────────────────────────────────────────── */

/// `host[:port]` of an engine URL, in lower case: what a server is known by,
/// and the only part of its address that is shown.
pub fn host_of(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = authority.rsplit('@').next().unwrap_or_default();
    let default_port = match url.split_once("://").map(|(scheme, _)| scheme) {
        Some("wss") => ":443",
        Some("ws") => ":80",
        _ => "",
    };
    host.strip_suffix(default_port)
        .unwrap_or(host)
        .to_ascii_lowercase()
}

/// Whether a host is on a network of one's own, as far as its name says.
fn is_private(host: &str) -> bool {
    let name = match host.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or_default(),
        None => host.split(':').next().unwrap_or_default(),
    };
    match name.parse::<IpAddr>().map(|ip| ip.to_canonical()) {
        Ok(IpAddr::V4(ip)) => {
            let [a, b, ..] = ip.octets();
            // The last is what tailscale and carriers give.
            ip.is_loopback()
                || ip.is_private()
                || ip.is_link_local()
                || (a == 100 && b & 0xc0 == 64)
        }
        Ok(IpAddr::V6(ip)) => {
            ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local()
        }
        Err(_) => {
            !name.contains('.')
                || [
                    ".localhost",
                    ".local",
                    ".internal",
                    ".lan",
                    ".home.arpa",
                    ".ts.net",
                ]
                .iter()
                .any(|end| name.ends_with(end))
        }
    }
}

/// Why this address can never connect, or must not, or nothing.
pub fn check_url(url: &str) -> Result<(), String> {
    let rest = ["wss://", "ws://"]
        .iter()
        .find_map(|scheme| url.strip_prefix(scheme))
        .filter(|_| !host_of(url).is_empty())
        .ok_or("an address starts with wss:// (or ws://) and names a host")?;
    // The SDK logs the address it dials.
    if rest.contains(['?', '#']) || rest.split('/').next().is_some_and(|a| a.contains('@')) {
        return Err("the address carries more than a host and a path".into());
    }
    let host = host_of(url);
    if url.starts_with("ws://") && !is_private(&host) {
        return Err(format!(
            "ws://{host} sends invites and tokens for anybody on the way to read; use wss:// there. ws:// is for a private network: its addresses, a name without a dot, or one that ends in .local, .internal, .lan, .home.arpa or .ts.net"
        ));
    }
    Ok(())
}

/// The address and the code of an invite, written for a machine (`wss://…#…`) or as a link (`https://…/#…`).
pub fn parse_invite(invite: &str) -> Result<(String, &str), String> {
    let (url, code) = invite
        .trim()
        .split_once('#')
        .filter(|(_, code)| is_like_a_code(code))
        .ok_or(
            "this is not an invite to a team; paste all of it, from the first letter to the last",
        )?;
    let url = door::address(url.trim_end_matches('/'));
    check_url(&url)?;
    // The server could only say that it does not know the code, and a door in front of it not even that.
    if !is_code(code) {
        return Err("part of this invite is missing; copy all of it and paste it again".into());
    }
    Ok((url, code))
}

/* ── the servers ──────────────────────────────────────────────────────── */

/// A team this machine joined.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Server {
    /// `host[:port]`: what `identity::token` and `identity::leave` take.
    pub server: String,
    /// The engine address a worker connects to.
    pub url: String,
    /// What the team calls the person of this machine.
    pub name: String,
    /// What the team calls the person of the machine it is on.
    pub host: Option<String>,
    /// `invite`, or the provider of the account this machine comes with.
    pub provider: String,
    pub joined_at: String,
    /// The secret that holds this machine's token.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(skip)]
    pub secret: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Servers {
    #[serde(default)]
    pub servers: Vec<Server>,
    /// The teams the person left on this machine and did not come back to, by `host[:port]`.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub left: BTreeSet<String>,
}

impl Servers {
    /// By `host[:port]` or address.
    pub fn find(&self, server: &str) -> Result<&Server, Error> {
        let wanted = host_of(server.trim());
        self.servers
            .iter()
            .find(|known| known.server == wanted)
            .ok_or_else(|| {
                coded(
                    NOT_JOINED,
                    format!("this machine is not on the team of {wanted}; join it with an invite (identity::join)"),
                )
            })
    }
}

/* ── this machine's token ─────────────────────────────────────────────── */

async fn secrets(iii: &IIIClient, function: &str, payload: Value) -> Result<Value, Error> {
    iii.call(CallRequest {
        function_id: format!("secrets::{function}"),
        payload,
        action: None,
        timeout_ms: Some(SECRET_TIMEOUT_MS),
    })
    .await
}

/// The name the secrets worker knows this worker by.
fn me() -> String {
    std::env::var("III_WORKER_NAME")
        .ok()
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| "identity".into())
}

/// Whether the secrets worker can take a token now. A vault that never held
/// anything can: its first value makes the key.
pub async fn can_keep_tokens(iii: &IIIClient) -> Result<(), Error> {
    let status = secrets(iii, "status", json!({})).await.map_err(|_| {
        coded(
            CANNOT_KEEP,
            "the secrets worker keeps this machine's token, and does not answer; add it (`iii call compose::add worker=secrets`) and join again",
        )
    })?;
    match cannot_open(&status["key"]) {
        None => Ok(()),
        Some(why) => Err(coded(CANNOT_KEEP, why)),
    }
}

/// What the person has to do about the vault's key, from `secrets::status`.
fn cannot_open(key: &Value) -> Option<String> {
    let reason = key["reason"].as_str();
    // A secrets worker that says nothing of its key says no when it is asked to store.
    if key["ok"] != false || reason == Some("no_master_key") {
        return None;
    }
    let reason = reason.unwrap_or("the key does not open the vault");
    let fix = key["fix"].as_str().map_or(String::new(), |fix| {
        format!("; run this where the engine runs: {fix}")
    });
    Some(format!(
        "the secrets worker cannot keep this machine's token ({reason}); see `iii call secrets::status` and join again{fix}"
    ))
}

/// Keep a token in the vault, readable by this worker alone. Answers the
/// secret's name.
pub async fn keep_token(iii: &IIIClient, server: &str, token: &str) -> Result<String, Error> {
    let host: String = server
        .to_ascii_uppercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .take(60)
        .collect();
    let part = uuid::Uuid::new_v4().simple().to_string()[..8].to_ascii_uppercase();
    let name = format!("IDENTITY_{host}_{part}");
    let kept = secrets(
        iii,
        "compare-and-set",
        json!({ "name": name, "expected": null, "value": token, "consumers": [me()] }),
    )
    .await;
    match kept {
        Ok(answer) if answer["swapped"] == true => Ok(name),
        Ok(_) => Err(coded(
            CANNOT_KEEP,
            "the secrets worker did not keep this machine's token",
        )),
        Err(error) => Err(coded(
            CANNOT_KEEP,
            format!("cannot keep this machine's token: {}", why(&error)),
        )),
    }
}

pub async fn forget_token(iii: &IIIClient, name: &str) {
    if let Err(error) = secrets(iii, "delete", json!({ "name": name })).await {
        tracing::warn!(
            name,
            error = why(&error),
            "identity did not delete the token of a team it left"
        );
    }
}

/// What to say of an error without what it was asked with.
fn why(error: &Error) -> String {
    match error {
        Error::Remote { code, .. } => code.clone(),
        Error::Timeout => "it did not answer".into(),
        _ => "the engine did not answer".into(),
    }
}

/// This machine's token for a server, for the workers that connect to it.
pub async fn token(iii: &IIIClient, server: &Server) -> Result<Token, Error> {
    let Some(name) = &server.secret else {
        return provider::token(iii, &server.provider, &server.server).await;
    };
    match secrets(iii, "resolve", json!({ "ref": format!("secret://{name}") })).await {
        Ok(answer) => match answer["value"].as_str().filter(|value| !value.is_empty()) {
            Some(value) => Ok(Token {
                token: value.to_string(),
                expires_at: None,
            }),
            None => Err(coded(
                UNAVAILABLE,
                format!("the secret {name} has no value"),
            )),
        },
        Err(Error::Remote { code, .. }) if code == "SECRET_NOT_FOUND" => Err(coded(
            NOT_JOINED,
            format!(
                "the secret {name}, this machine's token, is gone; leave the team and join it with a new invite"
            ),
        )),
        Err(error) => Err(coded(
            UNAVAILABLE,
            format!("cannot read this machine's token: {}", why(&error)),
        )),
    }
}

/* ── one call to a server ─────────────────────────────────────────────── */

/// Connect, make one call and disconnect. `bearer` opens the door in front of
/// the engine, if there is one.
pub async fn call_server(
    url: &str,
    bearer: &str,
    function_id: &str,
    payload: Value,
) -> Result<Value, Error> {
    let host = host_of(url);
    let client = register_worker(
        url,
        InitOptions {
            // Every field is set: the SDK's defaults name this machine's host and project.
            metadata: Some(WorkerMetadata {
                runtime: "rust".into(),
                version: env!("CARGO_PKG_VERSION").into(),
                name: format!("identity-client-{}", uuid::Uuid::new_v4().simple()),
                os: std::env::consts::OS.into(),
                description: Some("Another machine's identity, asking about this team.".into()),
                pid: Some(std::process::id()),
                telemetry: None,
                isolation: None,
                namespace: None,
            }),
            // Always set: without it the SDK sends $III_TOKEN, the credential of the engine on this machine.
            headers: Some(HashMap::from([(
                "Authorization".into(),
                format!("Bearer {bearer}"),
            )])),
            // This machine's traces stay on its own engine.
            otel: Some(OtelConfig {
                enabled: Some(false),
                ..OtelConfig::default()
            }),
            namespace: None,
            // The local supervisor's worker name and namespace mean nothing there.
            identity: WorkerIdentityMode::Explicit,
        },
    );
    let answer = async {
        client
            .wait_until_registered(REGISTER_WAIT)
            .await
            .map_err(|_| {
                coded(
                    UNAVAILABLE,
                    format!("cannot reach {host}, or it did not let this machine in"),
                )
            })?;
        client
            .call(CallRequest {
                function_id: function_id.to_string(),
                payload,
                action: None,
                timeout_ms: Some(CALL_TIMEOUT_MS),
            })
            .await
            .map_err(|error| match error {
                Error::Remote { code, .. } if code.eq_ignore_ascii_case("function_not_found") => {
                    coded(
                        UNAVAILABLE,
                        format!("no identity worker on {host} answers; it may be missing, restarting, or need an update"),
                    )
                }
                Error::Remote { code, message, .. } => coded(&code, message),
                _ => coded(UNAVAILABLE, format!("{host} did not answer")),
            })
    }
    .await;
    client.shutdown_async().await;
    answer
}

/// A new entry for a server this machine just joined.
pub fn joined(url: &str, provider: &str, name: &str, host: Option<String>, at: String) -> Server {
    Server {
        server: host_of(url),
        url: url.to_string(),
        name: name.to_string(),
        host,
        provider: provider.to_string(),
        joined_at: at,
        secret: None,
    }
}

/// Whether a server's token is this worker's to keep.
pub fn by_invite(server: &Server) -> bool {
    server.provider == INVITE
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_is_known_by_its_host() {
        for (url, host) in [
            ("wss://Team.example.com", "team.example.com"),
            ("wss://team.example.com:443/_iii/ws", "team.example.com"),
            ("ws://10.0.0.4:49200/x", "10.0.0.4:49200"),
            ("ws://h:80", "h"),
            ("ws://h:443", "h:443"),
            ("wss://ana:hunter2@h:1/x?token=hunter2", "h:1"),
            ("team.example.com", "team.example.com"),
        ] {
            assert_eq!(host_of(url), host, "{url}");
        }
    }

    #[test]
    fn an_address_that_can_never_connect_says_why() {
        for url in [
            "wss://team.example.com/",
            "ws://127.0.0.1:49200",
            "ws://192.168.0.7:49134/x",
            "ws://100.101.2.3:49134",
            "ws://[::1]:49134",
            "ws://[fd7a:115c::1]:49134",
            "ws://box:49134",
            "ws://Box.local",
            "ws://box.tail1234.ts.net:49134",
        ] {
            assert_eq!(check_url(url), Ok(()), "{url}");
        }
        for url in [
            "ws://team.example.com",
            "ws://8.8.8.8:49134",
            "ws://100.128.0.1",
            "ws://[2606:4700::1]:80",
            "ws://notlocal.example",
        ] {
            assert!(check_url(url).unwrap_err().contains("wss://"), "{url}");
        }
        for url in [
            "https://h",
            "h",
            "wss://",
            "wss://a:hunter2@h",
            "wss://h/?t=hunter2",
        ] {
            let why = check_url(url).unwrap_err();
            assert!(!why.contains("hunter2"), "{url}: {why}");
        }
    }

    #[test]
    fn an_invite_is_an_address_and_a_code() {
        let code = format!("idi_{}", "1f".repeat(32));
        assert_eq!(
            parse_invite(&format!(" wss://team.example.com/#{code} \n")),
            Ok(("wss://team.example.com".into(), code.as_str()))
        );
        let link = format!("https://team.example.com/x/#idl_{}", &code[4..]);
        let (url, code_of_link) = parse_invite(&link).unwrap();
        assert_eq!(url, "wss://team.example.com/x");
        assert!(code_of_link.starts_with("idl_"));
        for other in [
            String::new(),
            "wss://h".into(),
            code.clone(),
            format!("wss://h#{}", &code[4..]),
            format!("http://h#{code}"),
        ] {
            assert!(parse_invite(&other).is_err(), "{other:?}");
        }
        for cut in ["wss://h#idi_".into(), format!("wss://h#{}", &code[..67])] {
            let why = parse_invite(&cut).unwrap_err();
            assert!(why.contains("missing"), "{cut}: {why}");
        }
    }

    #[test]
    fn a_vault_that_cannot_take_a_token_says_what_to_do() {
        for good in [
            json!({ "ok": true }),
            json!({ "ok": false, "reason": "no_master_key" }),
            Value::Null,
        ] {
            assert_eq!(cannot_open(&good), None, "{good}");
        }
        let why =
            cannot_open(&json!({ "ok": false, "reason": "inside_project", "fix": "mkdir k" }));
        let why = why.unwrap();
        assert!(
            why.contains("inside_project") && why.ends_with("mkdir k"),
            "{why}"
        );
        assert!(cannot_open(&json!({ "ok": false })).is_some());
    }

    #[test]
    fn a_server_is_found_by_host_or_address() {
        let at = "2026-12-27T10:00:00.000Z".to_string();
        let servers = Servers {
            servers: vec![joined("wss://h/_iii/ws", INVITE, "ana", None, at)],
            ..Servers::default()
        };
        for same in ["h", " H ", "wss://h/_iii/ws", "wss://h:443"] {
            assert_eq!(servers.find(same).unwrap().name, "ana", "{same}");
        }
        let error = servers.find("other").unwrap_err();
        assert!(matches!(error, Error::Remote { code, .. } if code == NOT_JOINED));
    }
}
