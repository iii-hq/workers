//! A single writer reconciles the console entry and a separately persisted
//! registry. The console's configuration is never written by a manager.
mod api;
mod control;
mod dispatch;
mod policy;
pub(crate) mod scopes;
pub use api::*;
pub(crate) use control::Control;
pub use control::SessionGuard;
pub use policy::Policy;
use policy::Record;

use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use crate::{
    config::RawConfig,
    host::{Host, SecretError},
    server::Manager,
};

const REGISTRY: &str = "MCP_CLIENT_MANAGED";

pub(crate) enum Action<'a> {
    Approve(Option<&'a str>),
    Session,
}

pub(crate) fn caller() -> Option<String> {
    let invocation = iii_sdk::current_invocation()?;
    if invocation.activation.is_some() {
        return None;
    }
    let caller = invocation.caller?;
    caller.worker_id.filter(|id| !id.is_empty())?;
    caller.worker_name
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Registry {
    version: u8,
    servers: BTreeMap<String, Record>,
}

struct Snapshot {
    manual: RawConfig,
    registry: Registry,
    expected: Option<String>,
}

impl Snapshot {
    async fn read(host: &dyn Host) -> Result<Self, Code> {
        let expected = match host.resolve(&format!("secret://{REGISTRY}")).await {
            Ok(value) => Some(value),
            Err(SecretError::NotFound) => None,
            Err(_) => return Err(Code::Unavailable),
        };
        let registry = match &expected {
            Some(value) => serde_json::from_str(value).map_err(|_| Code::Unavailable)?,
            None => Registry {
                version: 1,
                servers: BTreeMap::new(),
            },
        };
        if registry.version != 1 {
            return Err(Code::Unavailable);
        }
        let manual = host.manual_config().await.map_err(|_| Code::Unavailable)?;
        Ok(Self {
            manual,
            registry,
            expected,
        })
    }

    async fn save(&self, host: &dyn Host) -> Result<(), Code> {
        let text = serde_json::to_string(&self.registry).map_err(|_| Code::Unavailable)?;
        if host
            .compare_and_set(REGISTRY, self.expected.as_deref(), &text)
            .await
            .map_err(|_| Code::Unavailable)?
        {
            Ok(())
        } else {
            Err(Code::Unavailable)
        }
    }

    fn no_manual(&self, name: &str) -> Result<(), Code> {
        if self.manual.0.contains_key(name) {
            Err(Code::ManualConflict)
        } else {
            Ok(())
        }
    }

    fn owned(&self, owner: &str, name: &str, fp: &str) -> Result<bool, Code> {
        self.no_manual(name)?;
        let Some(record) = self.registry.servers.get(name) else {
            return Ok(false);
        };
        if record.owner != owner {
            return Err(Code::NotOwner);
        }
        if record.fingerprint != fp {
            return Err(Code::FingerprintMismatch);
        }
        Ok(true)
    }

    async fn reconcile(&self, manager: &Arc<Manager>) {
        let mut raw = self.manual.clone();
        let mut managed = BTreeSet::new();
        for (name, record) in &self.registry.servers {
            // Retired owners have no claim on the console namespace. Keep
            // the record dormant, with its credentials in the separate slot.
            if manager.control.policy.target(&record.owner, name).is_err() {
                continue;
            }
            // A collision disables the name until the operator resolves it.
            // Neither source may silently inherit the other's approval.
            if raw.0.remove(name).is_some() {
                continue;
            }
            if let Ok(value) = manager.control.policy.current(name, record) {
                raw.0.insert(name.clone(), value.clone());
                managed.insert(name.clone());
            }
        }
        manager.apply_entries(raw, &managed).await;
    }
}

impl Manager {
    async fn snapshot(&self, caller: Option<&str>) -> Result<Snapshot, Code> {
        if !caller.is_some_and(|c| self.control.policy.manager(c)) {
            return Err(Code::NotOwner);
        }
        Snapshot::read(&*self.host()).await
    }

    /// Only the observer that serves this process's HTTP callback may
    /// complete managed sign-ins. The route is registered once at boot.
    pub fn set_callback_observer(&self, id: &str) {
        self.control
            .callback
            .set(id.to_owned())
            .expect("callback already registered");
    }

    pub async fn reload(self: &Arc<Self>) -> Result<(), String> {
        let _lock = self.control.writer.lock().await;
        if !self.control.policy.enabled() {
            self.apply_config(self.host().manual_config().await?).await;
        } else {
            match Snapshot::read(&*self.host()).await {
                Ok(snap) => snap.reconcile(self).await,
                Err(_) => {
                    // Reconcile unrelated console entries. Leave existing
                    // managed names alone until the registry can be read.
                    let mut raw = self.host().manual_config().await?;
                    raw.0.retain(|name, _| !self.control.policy.covers(name));
                    self.apply_unrelated(raw).await;
                    return Err("managed configuration unavailable".into());
                }
            }
        }
        Ok(())
    }

    pub async fn managed_list(&self, caller: Option<&str>) -> Result<List, Code> {
        let snap = self.snapshot(caller).await?;
        let mut servers = vec![];
        for (name, r) in &snap.registry.servers {
            if Some(r.owner.as_str()) != caller {
                continue;
            }
            servers.push(Row {
                stale: self.control.policy.current(name, r).is_err(),
                server: name.clone(),
                fingerprint: r.fingerprint.clone(),
                conflict: snap.manual.0.contains_key(name),
            });
        }
        Ok(List {
            servers,
            templates: self.control.policy.templates(caller.ok_or(Code::NotOwner)?),
        })
    }

    pub async fn managed_put(
        self: &Arc<Self>,
        caller: Option<&str>,
        req: Put,
    ) -> Result<Saved, Code> {
        let _lock = self.control.writer.lock().await;
        let owner = caller.ok_or(Code::NotOwner)?;
        let record =
            self.control
                .policy
                .validate(owner, &req.server, &req.entry, &req.fingerprint)?;
        let mut snap = self.snapshot(caller).await?;
        let selected = self.control.session(&req.server).await;
        let existing = snap.registry.servers.get(&req.server);
        let created = existing.is_none();
        snap.no_manual(&req.server)?;
        if let Some(old) = existing {
            if old.owner != owner {
                return Err(Code::NotOwner);
            }
            if old.url != record.url {
                return Err(Code::InvalidEntry);
            }
            if old.fingerprint != record.fingerprint {
                // A downgrade to automatic scope selection requires removal.
                if req.entry["auth"].get("scopes").is_none() {
                    return Err(Code::FingerprintMismatch);
                }
                self.retire_managed(&req.server, &old.url)
                    .await
                    .map_err(|_| Code::Unavailable)?;
            }
        }
        if existing.is_none_or(|old| old.fingerprint != record.fingerprint) {
            snap.registry.servers.insert(req.server.clone(), record);
            snap.save(&*self.host()).await?;
            snap = self.snapshot(caller).await?;
        }
        drop(selected);
        snap.reconcile(self).await;
        if !snap.owned(owner, &req.server, &req.fingerprint)?
            || !self.loaded_managed(&req.server, &req.fingerprint).await
        {
            return Err(Code::Unavailable);
        }
        Ok(Saved {
            server: req.server,
            fingerprint: req.fingerprint,
            created,
        })
    }

    pub async fn managed_remove(
        self: &Arc<Self>,
        caller: Option<&str>,
        req: Remove,
    ) -> Result<Removed, Code> {
        let _lock = self.control.writer.lock().await;
        let owner = caller.ok_or(Code::NotOwner)?;
        let mut snap = self.snapshot(caller).await?;
        let removed = snap.owned(owner, &req.server, &req.fingerprint)?;
        if !removed {
            self.control.policy.target(owner, &req.server)?;
        }
        if removed {
            snap.reconcile(self).await;
            let _selected = self.control.session(&req.server).await;
            self.retire_managed(&req.server, &snap.registry.servers[&req.server].url)
                .await
                .map_err(|_| Code::Unavailable)?;
            snap.registry.servers.remove(&req.server);
            snap.save(&*self.host()).await?;
        }
        snap.reconcile(self).await;
        Ok(Removed { removed })
    }

    /// Hold this name until the operation ends, even on a manual-only
    /// installation. Check the source too in case an update is still queued.
    pub(crate) async fn manual_access(
        &self,
        name: &str,
        fp: &str,
    ) -> Result<SessionGuard, iii_sdk::errors::Error> {
        let refused = || {
            iii_sdk::errors::Error::Handler("the manual MCP entry is unavailable or changed".into())
        };
        let guard = self.control.session(name).await;
        let config = if self.control.policy.enabled() {
            let snap = Snapshot::read(&*self.host()).await.map_err(|_| refused())?;
            if snap
                .registry
                .servers
                .get(name)
                .is_some_and(|r| self.control.policy.target(&r.owner, name).is_ok())
            {
                return Err(refused());
            }
            snap.manual
        } else {
            self.host().manual_config().await.map_err(|_| refused())?
        };
        let raw = config.0.get(name).ok_or_else(refused)?;
        if !self.approved_manual(name, fp, raw).await {
            return Err(refused());
        }
        Ok(guard)
    }

    // Hold the selected name through the operation. In particular
    // an old request must never fall through to a later console entry.
    pub(crate) async fn access(
        &self,
        name: &str,
        action: Action<'_>,
    ) -> Result<Option<SessionGuard>, iii_sdk::errors::Error> {
        let lock = self.control.selected(name).await;
        if lock.is_some() {
            self.owned_by_caller(name, action).await?;
        }
        Ok(lock)
    }

    /// Whether the caller may answer the forms of `name`. Without the lock:
    /// an answer may take as long as a call, and one for an entry or sign-in
    /// that changed since is refused by itself.
    pub(crate) async fn may_answer(&self, name: &str) -> Result<(), iii_sdk::errors::Error> {
        self.owned_by_caller(name, Action::Session).await
    }

    async fn owned_by_caller(
        &self,
        name: &str,
        action: Action<'_>,
    ) -> Result<(), iii_sdk::errors::Error> {
        use iii_sdk::errors::Error;
        let refused = || Error::Handler("managed MCP entry unavailable to this caller".into());
        // Ordinary console operations outside the configured prefixes don't
        // depend on the managed registry, even while its store is offline.
        if !self.control.policy.covers(name) {
            return Ok(());
        }
        let actor = caller();
        let snap = Snapshot::read(&*self.host()).await.map_err(|_| refused())?;
        if let Some(r) = snap
            .registry
            .servers
            .get(name)
            .filter(|r| self.control.policy.target(&r.owner, name).is_ok())
        {
            if Some(&r.owner) != actor.as_ref()
                || snap.manual.0.contains_key(name)
                || matches!(action,Action::Approve(fp) if fp!=Some(r.fingerprint.as_str()))
                || self.control.policy.current(name, r).is_err()
                || !self.loaded_managed(name, &r.fingerprint).await
            {
                return Err(refused());
            }
        } else if actor.is_some_and(|a| self.control.policy.manager(&a))
            || self.has_managed(name).await
        {
            return Err(refused());
        }
        Ok(())
    }
}
