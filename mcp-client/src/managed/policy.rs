//! A worker may create public-client OAuth entries for explicitly named
//! services. An approval covers a validated entry, never a caller-supplied
//! command, header, credential reference or arbitrary destination.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::Code;
use crate::config::{check_entry, valid_name};

#[derive(Default)]
pub struct Policy(BTreeMap<String, BTreeMap<String, String>>);

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Record {
    pub owner: String,
    pub url: String,
    pub fingerprint: String,
}

pub(super) fn entry(url: &str) -> Value {
    json!({"type":"http","url":url,"auth":{"type":"oauth"}})
}

impl Policy {
    pub fn parse(raw: &str) -> Result<Self, &'static str> {
        let rules: BTreeMap<String, BTreeMap<String, String>> =
            serde_json::from_str(raw).map_err(|_| "invalid MCP manager map")?;
        let mut prefixes: Vec<&str> = vec![];
        for (owner, services) in &rules {
            if owner.trim().is_empty() || services.is_empty() {
                return Err("each MCP manager needs a name and service");
            }
            for (prefix, target) in services {
                let url = url::Url::parse(target).map_err(|_| "invalid MCP manager URL")?;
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
                    || !check_entry(&format!("{prefix}a"), &entry(target), false)
                        .errors
                        .is_empty()
                {
                    return Err("expected a distinct name prefix and fixed HTTP OAuth service");
                }
                prefixes.push(prefix);
            }
        }
        Ok(Self(rules))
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

    pub(super) fn target(&self, owner: &str, name: &str) -> Result<&str, Code> {
        if !valid_name(name) {
            return Err(Code::InvalidEntry);
        }
        let services = self.0.get(owner).ok_or(Code::NotOwner)?;
        services
            .iter()
            .find_map(|(prefix, url)| {
                name.strip_prefix(prefix)
                    .filter(|suffix| valid_name(suffix))
                    .map(|_| url.as_str())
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
        let url = self.target(owner, name)?;
        if raw != &entry(url) {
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
            url: url.to_owned(),
            fingerprint: checked.fingerprint,
        })
    }
}
