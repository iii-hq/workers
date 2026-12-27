//! Resolve the grant on every authenticated request. Sessions retain the
//! client's identity, never a snapshot of the reads it once had.
use super::Policy;
use regex::Regex;
use serde_json::Value;
use std::{collections::BTreeSet, sync::LazyLock};

pub(super) enum Grant {
    Legacy,
    Only(BTreeSet<String>),
}

impl Grant {
    pub(super) fn from_client(client: &Value) -> Option<Self> {
        // Never ignore a restriction this worker cannot enforce.
        if client.get("scope").is_some() {
            return None;
        }
        // The registry selects records by caller. Check the audience again
        // when it is present, including on mixed-version deployments.
        if let Some(doors) = client.get("doors") {
            let mut mcp = false;
            for door in doors.as_array()? {
                match door.as_str()? {
                    "mcp" => mcp = true,
                    "engine" if client.get("functions").is_some() => (),
                    _ => return None,
                }
            }
            if !mcp {
                return None;
            }
        }
        let Some(functions) = client.get("functions") else {
            return Some(Self::Legacy);
        };
        let ids = functions.as_array()?;
        if ids.len() > 256 {
            return None;
        }
        static ID: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"^[a-z0-9][a-z0-9_-]*(::[a-z0-9][a-z0-9_-]*)+$").unwrap());
        let mut allowed = BTreeSet::new();
        for value in ids {
            let id = value.as_str()?;
            if id.len() > 128 || !ID.is_match(id) {
                return None;
            }
            allowed.insert(id.to_owned());
        }
        Some(Self::Only(allowed))
    }

    pub(super) fn owner<'a>(&self, policy: &'a Policy, id: &str) -> Option<&'a String> {
        if let Self::Only(ids) = self
            && !ids.contains(id)
        {
            return None;
        }
        policy.reads.get(id)
    }

    // Worker-wide instructions may name reads outside the client's grant.
    pub(super) fn offers_skills(&self) -> bool {
        matches!(self, Self::Legacy)
    }
}
