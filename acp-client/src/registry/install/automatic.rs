//! A daily look for agents whose owner asked for updates.

use std::sync::Arc;
use std::time::Duration;

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;
use tokio::sync::{OwnedRwLockReadGuard, OwnedRwLockWriteGuard, RwLock};

use super::priority::interruptible;
use super::{ANOTHER, Installs, Run, UNKNOWN, Yes, lock, persons};
use crate::manager::Manager;
use crate::registry::events::Change;
use crate::registry::record::{PREFIX, Version, Versions, key};
use crate::registry::updates::{self, DAY, Updates};
use crate::registry::{Agent, Platform};
use crate::writer::now_ms;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UpdatesRequest {
    pub id: String,
    pub fingerprint: String,
    pub enabled: bool,
    #[serde(default)]
    pub session_id: Option<Value>,
}

impl Installs {
    fn starts(&self, key: &str) -> Arc<RwLock<()>> {
        let mut starts = lock(&self.starts);
        starts.retain(|_, gate| Arc::strong_count(gate) > 1);
        starts.entry(key.to_string()).or_default().clone()
    }

    /// Take this before reading the entry, through claiming the turn or
    /// ending the short-lived process. A swap holds the other side.
    pub(crate) async fn using(&self, key: &str) -> Option<OwnedRwLockReadGuard<()>> {
        if !key.starts_with(PREFIX) {
            return None;
        }
        Some(self.starts(key).read_owned().await)
    }
}

impl Manager {
    pub async fn registry_updates(&self, req: UpdatesRequest) -> Result<(), String> {
        persons(&req.session_id)?;
        let agreed = req.enabled.then(Yes::now);
        self.installed
            .change(self.host().as_ref(), Change::Updates, |all| {
                let versions = all.get_mut(&req.id).ok_or(UNKNOWN)?;
                let now = versions.now.as_ref().ok_or(UNKNOWN)?;
                if now.fingerprint != req.fingerprint {
                    return Err(ANOTHER.into());
                }
                if req.enabled && now.program.command.is_empty() {
                    return Err(format!(
                        "{} is a library that goes with this version of iii, so it doesn't update by itself.",
                        now.name
                    ));
                }
                if req.enabled && now.source.is_none() {
                    return Err(
                        "Install this agent once more by hand before turning on updates.".into(),
                    );
                }
                if versions.updates.enabled != req.enabled {
                    versions.updates = Updates::default();
                    versions.updates.enabled = req.enabled;
                    versions.updates.agreed = agreed;
                }
                Ok(())
            })
            .await
    }

    /// Once after boot and then a day after each check. The timer doesn't
    /// keep a stopped worker alive.
    pub fn start_updates(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            loop {
                let Some(manager) = weak.upgrade() else {
                    return;
                };
                if manager.is_closing() {
                    return;
                }
                manager.check_updates(now_ms).await;
                drop(manager);
                tokio::time::sleep(Duration::from_secs(86_400)).await;
            }
        });
    }

    #[cfg(feature = "test-fixtures")]
    pub async fn check_updates_at(self: &Arc<Self>, now: i64) {
        self.check_updates(|| now).await;
    }

    async fn check_updates(self: &Arc<Self>, clock: impl Fn() -> i64) {
        let Some((_alone, stop)) = self.installs.priority.begin() else {
            return;
        };
        let Ok(all) = self.installed.all(self.host().as_ref()).await else {
            return;
        };
        let watching = |v: &Versions| v.updates.enabled && v.now.is_some() && v.new.is_none();
        if !all.values().any(watching) || self.is_closing() {
            return;
        }
        {
            let mut last = lock(&self.installs.last_check);
            let now = clock();
            if last.is_some_and(|at| now.saturating_sub(at) < DAY) {
                return;
            }
            *last = Some(now);
        }
        let current = self.shelf.current(&self.options.registry);
        let Some(Some(list)) = interruptible(&stop, current).await else {
            return;
        };
        for (id, versions) in all {
            if *stop.borrow() || self.is_closing() {
                break;
            }
            if !watching(&versions) {
                continue;
            }
            let Some(agent) = list.agent(&id) else {
                continue;
            };
            if let Err(error) = self.update_one(agent, &versions, &clock, &stop).await
                && error != super::STOPPED
            {
                tracing::warn!(%id, %error, "could not save the update");
            }
        }
    }

    /// Do not wait for a user. The next check can try again.
    fn idle(
        &self,
        id: &str,
    ) -> Option<(OwnedRwLockWriteGuard<()>, tokio::sync::OwnedMutexGuard<()>)> {
        let key = key(id);
        let starts = self.installs.starts(&key).try_write_owned().ok()?;
        let probe = self.probe_lock(&key).try_lock_owned().ok()?;
        (self.runs.live_sessions(&key) == 0 && !self.is_closing()).then_some((starts, probe))
    }

    async fn update_one(
        self: &Arc<Self>,
        agent: &Agent,
        versions: &Versions,
        clock: &impl Fn() -> i64,
        stop: &tokio::sync::watch::Sender<bool>,
    ) -> Result<(), String> {
        let id = &agent.id;
        let Some(old) = &versions.now else {
            return Ok(());
        };
        let mut state = versions.updates.clone();
        if !updates::newer(&old.version, &agent.version) || agent.way(Platform::here()).is_err() {
            state.clear_candidate();
            return self.save_updates(id, versions, state).await;
        }
        if !self.still_wanted(id, old, &state).await? {
            return Ok(());
        }
        let Some(page) = interruptible(stop, self.update_page(agent)).await else {
            return Ok(());
        };
        let Some(program) = page.program.as_ref() else {
            return Ok(());
        };
        let checksum = program
            .npm
            .as_ref()
            .map(|n| &n.list)
            .or(program.sha256.as_ref());
        let Some(checksum) = checksum else {
            return Ok(());
        };
        let ready = state.ready(&page.version, checksum, clock());
        self.save_updates(id, versions, state.clone()).await?;
        if !ready || !updates::allowed(old, &page, program) || self.idle(id).is_none() {
            return Ok(());
        }
        let Some(source) = old.source.as_ref() else {
            return Ok(());
        };
        if !self.still_wanted(id, old, &state).await? {
            return Ok(());
        }
        let run = Run {
            stopped: stop.clone(),
            ..Run::new(&page, program)
        };
        let Ok(mut version) = self
            .prepare(&run, &page, program.clone(), Some(source))
            .await
        else {
            self.sweep(id, false, None).await;
            return Ok(());
        };
        let trial = version.folder.clone();
        let result = async {
            if !self.still_wanted(id, old, &state).await? || self.idle(id).is_none() {
                return Ok(());
            }
            if self.try_start(&run, id, &version).await.is_err() {
                if !self.is_closing() && !*stop.borrow() {
                    self.installed.change(self.host().as_ref(), Change::UpdateFailed, |all| {
                        let v = all.get_mut(id).ok_or(UNKNOWN)?;
                        if *stop.borrow() {
                            return Err(super::STOPPED.into());
                        }
                        if v.updates.enabled && v.now.as_ref() == Some(old) {
                            v.updates = Updates::default();
                            v.updates.note = Some(format!(
                                "Version {} failed its first start, so iii kept {} and turned updates off.",
                                version.version, old.version
                            ));
                        }
                        Ok(())
                    }).await?;
                }
                return Ok(());
            }
            if *stop.borrow() {
                return Ok(());
            }
            if !matches!(self.damaged(id, versions).await, Ok(None)) {
                return Ok(());
            }
            let Some(_idle) = self.idle(id) else { return Ok(()) };
            version.updated_from = Some(old.version.clone());
            version.agreed = state.agreed.clone();
            version.installed_at_ms = clock();
            self.installed.change(self.host().as_ref(), Change::Updated, |all| {
                let v = all.get_mut(id).ok_or(UNKNOWN)?;
                if *stop.borrow() {
                    return Err(super::STOPPED.into());
                }
                if v.updates != state
                    || v.now.as_ref() != Some(old)
                    || v.new.is_some()
                    || self.is_closing()
                {
                    return Err(ANOTHER.into());
                }
                v.before = v.now.replace(version);
                v.updates.clear_candidate();
                Ok(())
            }).await?;
            self.reapply().await;
            Ok(())
        }.await;
        self.sweep(id, false, Some(trial)).await;
        result
    }

    async fn still_wanted(&self, id: &str, old: &Version, state: &Updates) -> Result<bool, String> {
        let all = self.installed.all(self.host().as_ref()).await?;
        Ok(all
            .get(id)
            .is_some_and(|v| v.updates == *state && v.now.as_ref() == Some(old) && v.new.is_none()))
    }

    async fn save_updates(
        &self,
        id: &str,
        before: &Versions,
        updates: Updates,
    ) -> Result<(), String> {
        if updates == before.updates {
            return Ok(());
        }
        self.installed
            .change(self.host().as_ref(), Change::Candidate, |all| {
                let v = all.get_mut(id).ok_or(UNKNOWN)?;
                if v != before {
                    return Err(ANOTHER.into());
                }
                v.updates = updates;
                Ok(())
            })
            .await
    }
}
