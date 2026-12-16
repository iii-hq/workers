// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Adapter wire copy of sandbox contract 1.8. These messages do not advertise
//! support, authenticate a caller, or authorize starting a worker.

use std::collections::BTreeMap;
use std::fmt;
use std::net::IpAddr;
use std::num::{NonZeroU16, NonZeroU64};

use iii_network::seal as journal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{WorkerBuildRef, WorkerMount, WorkerSource, validate_mounts};

/// The only `III_*` names of a sealed start's `env` that reach the guest: the run token
/// it presents to the sealed engine listener, its namespace, its configuration name and
/// its compose folder. Never `III_FX` or `III_INTERFACE`: the ceiling goes to the engine,
/// not to the guest.
pub const SEALED_GUEST_ENV: [&str; 4] = [
    "III_TOKEN",
    "III_NAMESPACE",
    "III_CONFIG_NAME",
    "III_COMPOSE_DIR",
];

/// The host as a sealed guest sees it (network slot zero, VM and jail alike). A
/// localhost `engine_url` is rewritten to it; the engine grant names it.
pub const SEALED_ENGINE_GATEWAY: &str = "100.96.0.1";

/// Fresh per-start correlation value, not a credential.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(try_from = "String")]
pub struct SealId(
    #[schemars(regex(pattern = "^[0-9a-f]{32}$"), length(min = 32, max = 32))] String,
);

impl TryFrom<String> for SealId {
    type Error = &'static str;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        if value.len() == 32
            && value
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            Ok(Self(value))
        } else {
            Err("seal_id must be 32 lowercase hexadecimal digits")
        }
    }
}

impl SealId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Canonical unbracketed IP literal or lowercase ASCII DNS name, never a URL.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(try_from = "String")]
pub struct SealHost(
    #[schemars(length(min = 1, max = 253), regex(pattern = "^[a-z0-9.:-]+$"))] String,
);

impl TryFrom<String> for SealHost {
    type Error = &'static str;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        let valid = if let Ok(ip) = value.parse::<IpAddr>() {
            ip.to_string() == value
        } else {
            // Numeric final labels admit resolver-dependent IPv4 shorthands.
            let last = value.rsplit('.').next().unwrap_or_default();
            value.len() <= 253
                && !last.bytes().all(|b| b.is_ascii_digit())
                && !last
                    .strip_prefix("0x")
                    .is_some_and(|s| s.bytes().all(|b| b.is_ascii_hexdigit()))
                && value.split('.').all(|label| {
                    (1..=63).contains(&label.len())
                        && !label.starts_with('-')
                        && !label.ends_with('-')
                        && label
                            .bytes()
                            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                })
        };
        if valid {
            Ok(Self(value))
        } else {
            Err("host must be a canonical DNS name or IP address")
        }
    }
}

impl SealHost {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SealDestination {
    pub host: SealHost,
    #[schemars(range(min = 1, max = 65535))]
    pub port: NonZeroU16,
}

impl From<SealDestination> for journal::SealDestination {
    fn from(destination: SealDestination) -> Self {
        Self {
            host: destination.host.0,
            port: destination.port.get(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SealMountKind {
    File,
    Directory,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SealMount {
    pub host_path: String,
    pub guest_path: String,
    pub kind: SealMountKind,
    pub read_only: bool,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WorkerSeal {
    pub seal_id: SealId,
    pub network: Vec<SealDestination>,
    pub mounts: Vec<SealMount>,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WorkerStartSealedRequest {
    pub auth: String,
    pub state_key: String,
    pub worker_name: String,
    pub source: WorkerSource,
    pub env: BTreeMap<String, String>,
    pub engine_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<WorkerBuildRef>,
    pub seal: WorkerSeal,
}

impl fmt::Debug for WorkerStartSealedRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WorkerStartSealedRequest")
            .finish_non_exhaustive()
    }
}

impl WorkerStartSealedRequest {
    /// Check lexical mount restrictions before acquiring resources. The caller
    /// must separately authenticate, pin, type-check and enforce the grants.
    pub fn validate(&self) -> Result<(), String> {
        let mounts: Vec<_> = self
            .seal
            .mounts
            .iter()
            .map(|m| WorkerMount {
                host_path: m.host_path.clone(),
                guest_path: m.guest_path.clone(),
                read_only: m.read_only,
            })
            .collect();
        validate_mounts(&mounts)
            .map_err(|_| "seal mount paths are invalid, reserved, or overlapping".into())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SealRun {
    #[serde(deserialize_with = "nonempty_vm_id")]
    #[schemars(length(min = 1))]
    pub vm_id: String,
    #[schemars(range(min = 1))]
    pub instance: NonZeroU64,
    pub seal_id: SealId,
}

fn check_vm_id(vm_id: &str) -> Result<(), &'static str> {
    if vm_id.trim().is_empty() {
        Err("run.vm_id must not be empty")
    } else {
        Ok(())
    }
}

fn nonempty_vm_id<'de, D: serde::Deserializer<'de>>(de: D) -> Result<String, D::Error> {
    let id = String::deserialize(de)?;
    check_vm_id(&id).map_err(serde::de::Error::custom)?;
    Ok(id)
}

impl TryFrom<&SealRun> for journal::SealRun {
    type Error = &'static str;

    fn try_from(run: &SealRun) -> Result<Self, Self::Error> {
        check_vm_id(&run.vm_id)?;
        Ok(Self {
            vm_id: run.vm_id.clone(),
            instance: run.instance.get(),
            seal_id: run.seal_id.as_str().to_owned(),
        })
    }
}

impl TryFrom<journal::SealRun> for SealRun {
    type Error = &'static str;

    fn try_from(run: journal::SealRun) -> Result<Self, Self::Error> {
        check_vm_id(&run.vm_id)?;
        Ok(Self {
            vm_id: run.vm_id,
            instance: NonZeroU64::new(run.instance).ok_or("run.instance must be nonzero")?,
            seal_id: run.seal_id.try_into()?,
        })
    }
}

/// Actual enforcement boundary from the authenticated ready report, not a start option.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SealBoundary {
    Vm,
    Jail,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WorkerStartSealedResponse {
    pub run: SealRun,
    pub boundary: SealBoundary,
}

impl WorkerStartSealedResponse {
    /// Correlate the attempt, then retain the full run for notices and reads.
    pub fn validate_for(&self, request: &WorkerStartSealedRequest) -> Result<(), String> {
        if self.run.seal_id != request.seal.seal_id || check_vm_id(&self.run.vm_id).is_err() {
            return Err("sealed start receipt does not identify the requested start".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SealEvent {
    #[schemars(range(min = 1))]
    pub sequence: NonZeroU64,
    pub at_ms: u64,
    pub host: SealHost,
    #[schemars(range(min = 1, max = 65535))]
    pub port: NonZeroU16,
}

impl TryFrom<journal::SealEvent> for SealEvent {
    type Error = &'static str;

    fn try_from(event: journal::SealEvent) -> Result<Self, Self::Error> {
        Ok(Self {
            sequence: NonZeroU64::new(event.sequence).ok_or("event.sequence must be nonzero")?,
            at_ms: event.at_ms,
            host: event.host.try_into()?,
            port: NonZeroU16::new(event.port).ok_or("event.port must be nonzero")?,
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WorkerSealBreach {
    pub run: SealRun,
    pub event: SealEvent,
}

impl TryFrom<journal::SealBreach> for WorkerSealBreach {
    type Error = &'static str;

    fn try_from(breach: journal::SealBreach) -> Result<Self, Self::Error> {
        Ok(Self {
            run: breach.run.try_into()?,
            event: breach.event.try_into()?,
        })
    }
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WorkerSealEventsRequest {
    pub auth: String,
    pub state_key: String,
    pub run: SealRun,
    /// Exclusive cursor, initially zero.
    pub after: u64,
}

impl fmt::Debug for WorkerSealEventsRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WorkerSealEventsRequest")
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WorkerSealEventsResponse {
    pub run: SealRun,
    pub events: Vec<SealEvent>,
    pub next: u64,
    pub dropped: u64,
}

impl WorkerSealEventsResponse {
    /// Convert only in the context of the actual read, never inferring its cursor from the page.
    pub fn from_journal(
        request: &WorkerSealEventsRequest,
        page: journal::SealEventPage,
    ) -> Result<Self, String> {
        let response = Self {
            run: page.run.try_into()?,
            events: page
                .events
                .into_iter()
                .map(SealEvent::try_from)
                .collect::<Result<_, _>>()?,
            next: page.next,
            dropped: page.dropped,
        };
        response.validate_for(request)?;
        Ok(response)
    }

    /// Account for every sequence in `(after, next]`. A valid page with loss is incomplete.
    pub fn validate_for(&self, request: &WorkerSealEventsRequest) -> Result<(), String> {
        if self.run != request.run || check_vm_id(&self.run.vm_id).is_err() {
            return Err("seal events do not identify the requested run".into());
        }
        let span = self
            .next
            .checked_sub(request.after)
            .ok_or("seal event cursor regressed")?;
        let mut previous = request.after;
        for event in &self.events {
            let sequence = event.sequence.get();
            if sequence <= previous || sequence > self.next {
                return Err(
                    "seal event sequences must increase within the requested interval".into(),
                );
            }
            previous = sequence;
        }
        let returned = u64::try_from(self.events.len()).map_err(|_| "too many seal events")?;
        if span.checked_sub(returned) != Some(self.dropped) {
            return Err("seal event loss does not account for the missing sequences".into());
        }
        Ok(())
    }
}
