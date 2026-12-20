//! A worker may create public-client OAuth entries for explicitly named
//! services. An approval covers a validated entry, never a caller-supplied
//! command, header, credential reference or arbitrary destination.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Code, Template};
use crate::config::{check_entry, valid_name};

#[derive(Default)]
pub struct Policy(
    BTreeMap<String, BTreeMap<String, Value>>,
    std::collections::BTreeSet<String>,
);

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Record {
    pub owner: String,
    pub url: String,
    pub fingerprint: String,
}

// Keep the old string form. An object is always a bounded template, never
// an implicit fallback to discovery when an option was misspelled.
fn normalize(target: &Value) -> Option<Value> {
    if let Some(url) = target.as_str() {
        return Some(json!({"type":"http","url":url,"auth":{"type":"oauth"}}));
    }
    let url = target["url"].as_str()?;
    let auth = &target["auth"];
    let scopes = auth["scopes"].as_array()?;
    let mut seen = std::collections::BTreeSet::new();
    for scope in scopes {
        let token = scope.as_str()?;
        if token.is_empty()
            || !token
                .bytes()
                .all(|b| matches!(b, 0x21 | 0x23..=0x5b | 0x5d..=0x7e))
            || !seen.insert(token)
        {
            return None;
        }
    }
    if seen.is_empty() {
        return None;
    }
    let mut options = json!({"scopes":scopes});
    if let Some(document) = auth.get("client_metadata_url") {
        let text = document.as_str()?;
        let parsed = url::Url::parse(text).ok()?;
        if parsed.scheme() != "https"
            || parsed.path() == "/"
            || parsed.as_str() != text
            || !parsed.username().is_empty()
            || parsed.password().is_some()
            || parsed.query().is_some()
            || parsed.fragment().is_some()
        {
            return None;
        }
        options["client_metadata_url"] = document.clone();
    }
    if target != &json!({"url":url,"auth":options}) {
        return None;
    }
    options["type"] = json!("oauth");
    Some(json!({"type":"http","url":url,"auth":options}))
}

impl Policy {
    pub fn parse(raw: &str) -> Result<Self, &'static str> {
        let mut rules: BTreeMap<String, BTreeMap<String, Value>> =
            serde_json::from_str(raw).map_err(|_| "invalid MCP manager map")?;
        let mut prefixes: Vec<&str> = vec![];
        for (owner, services) in &mut rules {
            if owner.is_empty()
                || owner.trim() != owner
                || owner.contains('*')
                || services.is_empty()
            {
                return Err("each MCP manager needs a name and service");
            }
            for (prefix, target) in services {
                *target = normalize(target).ok_or("invalid MCP OAuth template")?;
                let url = url::Url::parse(target["url"].as_str().ok_or("invalid MCP manager URL")?)
                    .map_err(|_| "invalid MCP manager URL")?;
                if !prefix.ends_with('-')
                    || !valid_name(&format!("{prefix}a"))
                    || prefixes
                        .iter()
                        .any(|p| p.starts_with(prefix) || prefix.starts_with(p))
                    || !url.username().is_empty()
                    || url.password().is_some()
                    || url.query().is_some()
                    || url.fragment().is_some()
                    || !(url.scheme() == "https"
                        || (url.scheme() == "http" && url.host_str() == Some("127.0.0.1")))
                    || !check_entry(&format!("{prefix}a"), target, false)
                        .errors
                        .is_empty()
                {
                    return Err("expected a distinct name prefix and fixed HTTP OAuth service");
                }
                prefixes.push(prefix);
            }
        }
        Ok(Self(rules, Default::default()))
    }

    pub fn with_readers(mut self, raw: &str) -> Result<Self, &'static str> {
        self.1 = serde_json::from_str(raw).map_err(|_| "invalid MCP binding readers")?;
        if self
            .1
            .iter()
            .any(|s| s.trim().is_empty() || s.trim() != s || s.contains('*'))
        {
            return Err("expected exact MCP reader names");
        }
        Ok(self)
    }

    pub(super) fn reader(&self, actor: &str) -> bool {
        self.1.contains(actor)
    }

    pub(super) fn enabled(&self) -> bool {
        !self.0.is_empty()
    }

    pub(crate) fn covers(&self, name: &str) -> bool {
        self.0
            .values()
            .any(|services| services.keys().any(|prefix| name.starts_with(prefix)))
    }

    pub(super) fn manager(&self, worker: &str) -> bool {
        self.0.contains_key(worker)
    }

    pub(super) fn templates(&self, owner: &str) -> Vec<Template> {
        self.0[owner]
            .iter()
            .map(|(prefix, entry)| Template {
                prefix: prefix.clone(),
                entry: entry.clone(),
            })
            .collect()
    }

    pub(super) fn current(&self, name: &str, record: &Record) -> Result<&Value, Code> {
        let target = self.target(&record.owner, name)?;
        if target["url"] != record.url || crate::config::fingerprint(target) != record.fingerprint {
            return Err(Code::FingerprintMismatch);
        }
        Ok(target)
    }

    pub(super) fn target(&self, owner: &str, name: &str) -> Result<&Value, Code> {
        if !valid_name(name) {
            return Err(Code::InvalidEntry);
        }
        let services = self.0.get(owner).ok_or(Code::NotOwner)?;
        services
            .iter()
            .find_map(|(prefix, url)| {
                name.strip_prefix(prefix)
                    .filter(|suffix| valid_name(suffix))
                    .map(|_| url)
            })
            .ok_or(Code::NotOwner)
    }

    pub(super) fn validate(
        &self,
        owner: &str,
        name: &str,
        raw: &Value,
        expected: &str,
    ) -> Result<Record, Code> {
        let template = self.target(owner, name)?;
        if raw != template {
            return Err(Code::InvalidEntry);
        }
        let checked = check_entry(name, raw, false);
        if checked.entry.is_none() || !checked.warnings.is_empty() {
            return Err(Code::InvalidEntry);
        }
        if expected != checked.fingerprint {
            return Err(Code::FingerprintMismatch);
        }
        Ok(Record {
            owner: owner.to_owned(),
            url: template["url"]
                .as_str()
                .ok_or(Code::InvalidEntry)?
                .to_owned(),
            fingerprint: checked.fingerprint,
        })
    }
}
