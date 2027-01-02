//! Where people with an invite come in: the address of an rbac-proxy in
//! front of this engine that shows a browser [`invite_page`], so that an
//! invite is a link to click. The address is the operator's own, or that of a
//! tunnel which this worker keeps open.
//!
//! The code of an invite is behind the `#` of the link, which a browser sends
//! to nobody: the page hands it to the iii of whoever opened it.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient};
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::{Value, json};

use crate::client;
use crate::provider::{UNAVAILABLE, coded};

const TUNNEL: &str = "tunnel:";
/// Who holds the lease, for the tunnel worker.
const CONSUMER: &str = "identity";
/// A door that nobody keeps closes soon, also when nobody could say so. The address stays the same after it.
const LEASE_HOURS: i64 = 3;
const RENEW: Duration = Duration::from_secs(60 * 60);
/// How soon a change of the settings, or a tunnel worker that came back, is noticed.
pub const LOOK_AGAIN: Duration = Duration::from_secs(20);

/// The `invite_door` setting.
#[derive(Debug, PartialEq, Eq)]
pub enum Door {
    None,
    Address(String),
    Tunnel(String),
}

impl Door {
    pub fn of(setting: &str) -> Result<Self, String> {
        if setting.is_empty() {
            return Ok(Self::None);
        }
        if let Some(target) = setting.strip_prefix(TUNNEL) {
            let fits = (1..=63).contains(&target.len())
                && target
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
            return if fits {
                Ok(Self::Tunnel(target.into()))
            } else {
                Err(format!(
                    "invite_door: {target:?} is not a target of the tunnel worker"
                ))
            };
        }
        if !setting.starts_with("https://") {
            return Err("invite_door is an https:// address, or tunnel:<target>".into());
        }
        client::check_url(&address(setting)).map_err(|why| format!("invite_door: {why}"))?;
        Ok(Self::Address(setting.into()))
    }
}

/// Where a machine connects, for the page a browser opens. Anything else is as it was.
pub fn address(page: &str) -> String {
    match page.strip_prefix("https://") {
        Some(rest) => format!("wss://{rest}"),
        None => page.to_string(),
    }
}

async fn tunnel(iii: &IIIClient, function: &str, payload: Value) -> Result<Value, Error> {
    iii.call(CallRequest {
        function_id: format!("tunnel::{function}"),
        payload,
        action: None,
        timeout_ms: Some(10_000),
    })
    .await
}

/// Members keep the address they came in by, so it has to be the same after a restart. `cloudflared` gets another each
/// time, and the tunnel worker names only the provider that does not.
fn keeps_its_address(status: &Value) -> Result<(), String> {
    match status["provider"].as_str() {
        Some("opentunnel") => Ok(()),
        _ => Err("its address changes at every start, and members would lose the team; set `provider: opentunnel` in the settings of the tunnel worker".into()),
    }
}

/// The address of the page now, without a `/` at its end; `None` when invites have none.
pub async fn page(iii: &IIIClient, setting: &str) -> Result<Option<String>, Error> {
    let target = match Door::of(setting) {
        Ok(Door::Tunnel(target)) => target,
        Ok(Door::Address(page)) => return Ok(Some(page)),
        _ => return Ok(None),
    };
    let status = tunnel(iii, "status", json!({ "tunnel_id": target })).await;
    let closed = |why: String| {
        coded(
            UNAVAILABLE,
            format!(
                "the tunnel {target} (invite_door in the identity settings) is not open: {why}"
            ),
        )
    };
    match status {
        Ok(status) => match status["public_url"].as_str() {
            _ if keeps_its_address(&status).is_err() => {
                Err(closed(keeps_its_address(&status).unwrap_err()))
            }
            Some(url) if url.starts_with("https://") => {
                Ok(Some(url.trim_end_matches('/').to_string()))
            }
            _ => Err(closed(
                status["error"]
                    .as_str()
                    .or(status["status"].as_str())
                    .unwrap_or("it says nothing of itself")
                    .to_string(),
            )),
        },
        Err(error) => Err(closed(error.to_string())),
    }
}

/// What this worker holds of the tunnel worker.
pub struct Lease {
    target: String,
    id: String,
    at: Instant,
}

/// Make the lease what the settings ask for, and the one that is held last longer.
pub async fn hold(iii: &IIIClient, target: Option<String>, held: Option<Lease>) -> Option<Lease> {
    let held = match held {
        Some(lease) if target.as_ref() == Some(&lease.target) => {
            if lease.at.elapsed() < RENEW {
                return Some(lease);
            }
            Some(lease)
        }
        Some(lease) => {
            // It ends by itself when the tunnel worker does not hear this.
            let _ = tunnel(iii, "release", json!({ "lease_id": lease.id })).await;
            None
        }
        None => None,
    };
    let target = target?;
    if let Ok(status) = tunnel(iii, "status", json!({ "tunnel_id": target })).await
        && let Err(why) = keeps_its_address(&status)
    {
        tracing::warn!(
            target,
            why,
            "identity does not open this tunnel for invites"
        );
        return held;
    }
    let until = crate::team::stamp(chrono::Utc::now() + chrono::Duration::hours(LEASE_HOURS));
    let ask = json!({ "consumer_id": CONSUMER, "tunnel_id": target, "expires_at": until });
    match tunnel(iii, "acquire", ask).await {
        Ok(lease) => Some(Lease {
            id: lease["lease_id"].as_str().unwrap_or_default().to_string(),
            target,
            at: Instant::now(),
        }),
        Err(error) => {
            tracing::warn!(target, %error, "identity cannot keep the tunnel open that people with an invite come in by");
            held
        }
    }
}

/// An answer to a browser, as rbac-proxy's `page_function_id` gives it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Page {
    pub status_code: u16,
    pub headers: BTreeMap<String, String>,
    pub body: String,
}

/// The page of an invite. `host` is what the team calls the person of this machine: a name, so letters, digits, `.`,
/// `-` and `_`.
pub fn invite_page(host: Option<&str>) -> Page {
    let nonce = uuid::Uuid::new_v4().simple().to_string();
    let title = match host {
        Some(host) => format!("Join {host}’s board"),
        None => "Join a team’s board".into(),
    };
    let headers = [
        ("content-type", "text/html; charset=utf-8".to_string()),
        ("cache-control", "no-store".into()),
        ("referrer-policy", "no-referrer".into()),
        ("x-content-type-options", "nosniff".into()),
        ("x-robots-tag", "noindex".into()),
        (
            "content-security-policy",
            format!(
                "default-src 'none'; style-src 'nonce-{nonce}'; script-src 'nonce-{nonce}'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'"
            ),
        ),
    ];
    Page {
        status_code: 200,
        headers: headers
            .into_iter()
            .map(|(name, value)| (name.to_string(), value))
            .collect(),
        body: include_str!("invite.html")
            .replace("{{nonce}}", &nonce)
            .replace("{{title}}", &title),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_door_is_an_address_or_a_tunnel() {
        assert_eq!(Door::of(""), Ok(Door::None));
        assert_eq!(Door::of("tunnel:team"), Ok(Door::Tunnel("team".into())));
        let own = "https://team.example.com/x";
        assert_eq!(Door::of(own), Ok(Door::Address(own.into())));
        assert_eq!(address(own), "wss://team.example.com/x");
        assert_eq!(address("ws://10.0.0.4"), "ws://10.0.0.4");
    }

    #[test]
    fn the_page_runs_only_its_own_script() {
        let page = invite_page(Some("clara"));
        let policy = &page.headers["content-security-policy"];
        let nonce = policy.split("'nonce-").nth(1).unwrap();
        let nonce = nonce.split('\'').next().unwrap();
        assert!(page.body.contains(&format!("<script nonce=\"{nonce}\">")));
        assert!(page.body.contains("Join clara’s board"));
        assert!(!page.body.contains("{{"), "nothing is left to fill in");
        for outside in ["src=", "<link", "@import", "onclick="] {
            assert!(!page.body.contains(outside), "{outside}");
        }
    }
}
