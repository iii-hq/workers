//! A signed POST can start a saved agent between its timed runs.

mod reading;
mod request;
pub use reading::Reading;
pub use request::Request;
use std::time::Duration;

use ring::hmac;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::bus::{Bus, Outgoing};
use crate::definition::{Definition, Refusal, Work};
use crate::log::Log;

pub const RECEIVE: &str = "cron::webhook::receive";
pub const DESCRIPTION: &str = "Receive a signed JSON object over HTTP for one saved agent schedule. At most 256 KiB, ten starts a minute and five waiting. A 202 accepts or ignores a filtered or repeated delivery. Other requests get an empty 404. A delivery waits up to an hour for its target.";
pub const ROUTE: &str = "/webhooks/cron/:endpoint";
const LIMIT: usize = 256 * 1024;
pub(crate) const HOUR: i64 = 3_600_000;

pub fn response(accepted: bool) -> Value {
    json!({"status_code": if accepted {202} else {404}, "headers":{"content-type":"text/plain"}, "body":""})
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Signature {
    #[default]
    Github,
    Plain,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Filter {
    path: String,
    op: String,
    values: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    signature: Signature,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub generation: Option<String>,
    filters: Vec<Filter>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Webhook {
    pub endpoint: String,
    #[serde(flatten)]
    pub settings: Settings,
}

/// Whether the person asks: `agent` says that the call names a chat or a
/// grant. Outside a served call it is cron itself.
pub(crate) fn asked_by_the_person(agent: bool) -> bool {
    !agent
        && crate::manage::FROM_THE_PERSON
            .try_with(|person| *person)
            .unwrap_or(true)
}

pub(crate) fn guard(protected: bool, agent: bool) -> Result<(), Refusal> {
    if protected && !asked_by_the_person(agent) {
        return Err(Refusal {
            code: "WEBHOOK_PERSON_REQUIRED",
            message:
                "Only the person changes a schedule with a webhook, in the iii app or the Console."
                    .into(),
        });
    }
    Ok(())
}

fn invalid(field: &str) -> Refusal {
    Refusal {
        code: "INVALID_WEBHOOK",
        message: format!("Check {field} for this webhook."),
    }
}

fn path_ok(path: &str) -> bool {
    path.len() <= 256
        && path.strip_prefix("body.").is_some_and(|p| {
            p.split('.').count() <= 32
                && p.split('.').all(|part| {
                    !part.is_empty()
                        && part
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
                })
        })
}

/// Whether an agent could take the prompt for a command: the outside values
/// would be a part of it. None of the signs may come before the first letter
/// or digit that is seen, whatever stands around them.
fn starts_as_command(prompt: &str) -> bool {
    let unseen_letter = |c: char| {
        matches!(
            c,
            '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}' | '\u{3164}' | '\u{ffa0}'
        )
    };
    prompt
        .chars()
        .take_while(|c| !c.is_alphanumeric() || unseen_letter(*c))
        .any(|c| matches!(c, '!' | '/' | '&' | '#'))
}

fn paths(definition: &Definition) -> Result<Vec<&str>, Refusal> {
    let Work::Agent { agent } = &definition.target else {
        return Err(invalid("target.agent"));
    };
    let mut rest = agent.prompt.as_str();
    let mut paths = Vec::new();
    let error = || {
        invalid(
            "target.agent.prompt (start it with a word, not with ! / & or #, and use up to 32 {{body.field}} or {{event}} references)",
        )
    };
    if starts_as_command(rest) {
        return Err(error());
    }
    while let Some((before, after)) = rest.split_once("{{") {
        let (path, tail) = after.split_once("}}").ok_or_else(error)?;
        if before.contains("}}") || (path != "event" && !path_ok(path)) || paths.len() >= 32 {
            return Err(error());
        }
        paths.push(path);
        rest = tail;
    }
    if rest.contains("}}") {
        return Err(error());
    }
    Ok(paths)
}

impl Webhook {
    pub fn new(settings: Settings) -> Self {
        let random = || uuid::Uuid::new_v4().simple().to_string();
        Self {
            endpoint: format!("{}{}", random(), random()),
            settings,
        }
    }

    pub(crate) fn check(&self, definition: &Definition) -> Result<(), Refusal> {
        paths(definition)?;
        if self.endpoint.len() != 64 || !self.endpoint.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(invalid("webhook.endpoint"));
        }
        if self
            .settings
            .generation
            .as_ref()
            .is_some_and(|g| g.len() != 64 || !g.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Err(invalid("webhook.generation"));
        }
        if self.settings.filters.len() > 16 {
            return Err(invalid("webhook.filters (at most 16)"));
        }
        for (i, f) in self.settings.filters.iter().enumerate() {
            let bad = |field: &str| invalid(&format!("webhook.filters[{i}].{field}"));
            if !path_ok(&f.path) {
                return Err(bad("path"));
            }
            if !matches!(f.op.as_str(), "equals" | "not_equals" | "one_of") {
                return Err(bad("op"));
            }
            if !(1..=32).contains(&f.values.len())
                || (f.op != "one_of" && f.values.len() != 1)
                || f.values.iter().any(|v| v.len() > 512)
            {
                return Err(bad("values"));
            }
        }
        Ok(())
    }

    pub fn name(&self, id: &str) -> Option<String> {
        self.settings
            .generation
            .as_ref()
            .map(|g| format!("CRON_WEBHOOK_{id}_{g}"))
    }

    pub(crate) async fn key(&self, bus: &dyn Bus, id: &str) -> Option<hmac::Key> {
        let name = self.name(id)?;
        let call = |id: &str, payload| bus.call(Outgoing::new(id, payload, Duration::from_secs(2)));
        let meta = call("secrets::get", json!({"name":name})).await.ok()?;
        if !meta["created_by"].is_null() || meta["consumers"] != json!(["cron"]) {
            return None;
        }
        let answer = call("secrets::resolve", json!({"ref":name})).await.ok()?;
        let secret = answer["value"]
            .as_str()?
            .strip_prefix("cron:v1:")?
            .strip_suffix(":end")
            .filter(|v| v.trim().len() >= 16)?;
        Some(hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes()))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Delivery {
    body: [u8; 32],
    id: Option<[u8; 32]>,
    pub at: i64,
    pub revision: u64,
    pub pending: Option<String>,
    pub started: Option<i64>,
    tag: Vec<u8>,
}

impl Delivery {
    pub fn current(&self, d: &Definition, fired: u64, now: i64) -> bool {
        d.enabled
            && d.webhook.is_some()
            && self.revision == d.revision
            && self.at > now - HOUR
            && !d.is_over(fired, now)
    }

    fn message(&self, d: &Definition) -> Vec<u8> {
        format!(
            "cron\0{}",
            json!([
                d.id,
                d.target,
                d.webhook,
                self.revision,
                self.body,
                self.id,
                self.pending
            ])
        )
        .into_bytes()
    }

    pub async fn valid(&self, bus: &dyn Bus, d: &Definition) -> Option<bool> {
        let key = d.webhook.as_ref()?.key(bus, &d.id).await?;
        Some(hmac::verify(&key, &self.message(d), &self.tag).is_ok())
    }

    pub fn repeated(&self, log: &Log) -> bool {
        log.deliveries
            .iter()
            .any(|old| old.body == self.body || (old.id.is_some() && self.id == old.id))
    }
}

pub fn room(log: &Log, now: i64) -> bool {
    log.deliveries
        .iter()
        .filter(|d| d.pending.is_some())
        .count()
        < 5
        && log
            .deliveries
            .iter()
            .filter(|d| d.at > now - 60_000)
            .count()
            < 10
}

pub fn prune(log: &mut Log, now: i64) {
    log.deliveries
        .retain(|d| d.pending.is_some() || d.started.unwrap_or(d.at) > now - HOUR);
}
