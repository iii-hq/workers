//! Which profile a tab is in, where each is on disk, and which tabs agents may
//! use. The list of profiles and its rules are `crate::profiles`; the browsers
//! that run on them are `browsers.rs`.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::browsers::engine_check;
use super::{Sessions, Tab};
use crate::events::ON_RECORDING_CHANGED_FN;
use crate::functions::recording::{RECORDING_LIST_ID, RECORDING_START_ID, RECORDING_STOP_ID};
use crate::functions::{
    CLEAR_BROWSER_DATA_ID, HANDOFF_CONFIRM_ID, HANDOFF_ID, SESSIONS_LIST_ID, SESSIONS_START_ID,
};
use crate::profile::create_private_dir;
use crate::profiles::{DEFAULT_ID, Profile, TabProfile};
use crate::recorder::library::RecordingInfo;

/// Holds a folder per profile beside the default one. Not called `profiles`:
/// the default one's folder, `profile`, would be the beginning of its path, and
/// processes are told apart by the path they name.
pub(super) const OWN_PROFILES: &str = "own-profiles";

/// Why a tab sleeps that nobody left alone long enough.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AsleepBecause {
    /// Another profile's browser needed the room (`max_browsers`).
    MakeRoom,
    /// The browser of its profile died.
    Crashed,
}

impl Tab {
    /// The id of the profile whose browser the tab runs in. An incognito tab
    /// runs in the default one's, in a context that shares nothing with it.
    pub fn profile_id(&self) -> &str {
        self.profile.as_deref().unwrap_or(DEFAULT_ID)
    }

    pub fn asleep_because(&self) -> Option<AsleepBecause> {
        *self
            .asleep_because
            .lock()
            .unwrap_or_else(|p| p.into_inner())
    }

    pub(super) fn slept_because(&self, reason: Option<AsleepBecause>) {
        *self
            .asleep_because
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = reason;
    }
}

/// Also of a profile the list does not name, or cannot since it is unreadable.
fn chromium_dirs_in(own_profiles: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(own_profiles) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|entry| entry.path().join("chromium"))
        .collect()
}

// Where a profile is on disk.
impl Sessions {
    pub(super) fn own_profiles_dir(&self) -> PathBuf {
        self.data_dir.join(OWN_PROFILES)
    }

    pub(super) fn own_dir(&self, profile: &str) -> PathBuf {
        self.own_profiles_dir().join(profile)
    }

    /// The folder Chromium runs on.
    pub fn chromium_dir(&self, profile: &str) -> PathBuf {
        if profile == DEFAULT_ID {
            self.profile_dir()
        } else {
            self.own_dir(profile).join("chromium")
        }
    }

    /// Each profile's downloads go with it when it is cleared.
    pub(super) fn downloads_dir_of(&self, profile: Option<&str>) -> PathBuf {
        match profile {
            Some(profile) => self.own_dir(profile).join("downloads"),
            None => self.downloads_dir(),
        }
    }

    pub(super) fn upload_root(&self, tab: &Tab) -> PathBuf {
        if tab.persists() {
            self.uploads_dir_of(tab.profile_id())
        } else {
            self.temporary_uploads.clone()
        }
    }

    pub(super) fn uploads_dir_of(&self, profile: &str) -> PathBuf {
        if profile == DEFAULT_ID {
            self.data_dir.join("uploads")
        } else {
            self.own_dir(profile).join("uploads")
        }
    }

    pub(super) fn upload_roots(&self) -> impl Iterator<Item = PathBuf> + '_ {
        self.profiles
            .all()
            .0
            .into_iter()
            .map(|p| self.uploads_dir_of(&p.id))
    }

    /// Collect before the first call, while none of these can be ours.
    pub fn left_uploads(&self) -> Vec<PathBuf> {
        self.upload_roots()
            .chain(std::iter::once(std::env::temp_dir()))
            .flat_map(|root| crate::field::ask::left_folders(&root))
            .collect()
    }

    /// Every folder a Chromium of this worker may have been started on.
    pub(super) fn chromium_dirs(&self) -> Vec<PathBuf> {
        let mut dirs = vec![self.profile_dir()];
        dirs.extend(chromium_dirs_in(&self.own_profiles_dir()));
        dirs
    }
}

// Which tab is whose.
impl Sessions {
    /// What a viewer shows of the profile a tab is in; None for the default
    /// one. Without a name, it is gone.
    pub fn profile_of(&self, tab: &Tab) -> Option<TabProfile> {
        let id = tab.profile.clone()?;
        let name = self.profiles.get(&id).ok().flatten().map(|p| p.name);
        Some(TabProfile { id, name })
    }

    /// The profile a new tab goes to: the one `wanted` names, or the default
    /// one. `Ok(None)` is the default one, and for an incognito tab none.
    pub fn profile_to_open(
        &self,
        wanted: Option<&str>,
        incognito: bool,
        agent: bool,
    ) -> Result<Option<String>, String> {
        let wanted = wanted.map(str::trim);
        if wanted == Some("") {
            return Err("profile is empty; leave it out for the default one".to_string());
        }
        if incognito {
            return match wanted {
                Some(_) => Err(
                    "an incognito tab is in no browser profile, since it keeps nothing; leave out \
                     `profile` or `incognito`"
                        .to_string(),
                ),
                None => Ok(None),
            };
        }
        let found = self.profiles.find(wanted.unwrap_or(DEFAULT_ID))?;
        match (found, wanted) {
            (Some(profile), _) if !agent || profile.agents => {
                engine_check(&profile.id, self.config.load().engine)?;
                Ok((!profile.is_default()).then_some(profile.id))
            }
            (_, None) => Err(
                "agents may not use the default browser profile; name one from \
                 browser::profiles::list, or open an incognito tab"
                    .to_string(),
            ),
            // The same for one that is closed to agents: it is not named to them.
            (_, Some(wanted)) => Err(format!(
                "there is no browser profile {wanted:?}{}; browser::profiles::list names them",
                if agent { " for agents" } else { "" }
            )),
        }
    }

    /// Refuse to wake a tab whose own profile cannot be opened, and make the
    /// folders of one that can. The caller holds `activate_lock`, so none is
    /// made for a profile that is being removed.
    pub(super) async fn check_profile_of(&self, tab: &Tab) -> Result<(), String> {
        let Some(id) = &tab.profile else {
            return Ok(());
        };
        let Some(profile) = self.profiles.get(id)? else {
            return Err(format!(
                "the browser profile of tab '{}' is gone, and the tab opens in no other one; \
                 close it, and open its address in a new tab",
                tab.id
            ));
        };
        let engine = self.running_engine(id).await;
        engine_check(id, engine.unwrap_or(self.config.load().engine))?;
        let ready = match std::fs::read_dir(self.chromium_dir(id)) {
            // There is none before Chromium first starts.
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => [
                self.own_profiles_dir(),
                self.own_dir(id),
                self.downloads_dir_of(Some(id)),
            ]
            .iter()
            .try_for_each(|dir| create_private_dir(dir)),
        };
        ready.map_err(|e| {
            format!(
                "the folder of browser profile \"{}\" cannot be used, and the tab opens in no \
                 other one: {e}",
                profile.name
            )
        })
    }

    /// The regular tabs of a profile, live or asleep.
    pub fn tabs_of(&self, profile: &str) -> Vec<Arc<Tab>> {
        let mut tabs = self.list_tabs();
        tabs.retain(|tab| tab.persists() && tab.profile_id() == profile);
        tabs
    }

    /// Tell viewers again what the profile's tabs look like.
    pub async fn announce_tabs_of(&self, profile: &str) {
        for tab in self.tabs_of(profile) {
            self.emit_updated(&tab).await;
        }
    }
}

// What agents may not see.
impl Sessions {
    fn closed_to_agents(&self, tab: &Tab) -> bool {
        tab.persists() && !self.profiles.open_to_agents(tab.profile_id())
    }

    /// Whether agents may use the tab.
    pub fn open_to_agents(&self, tab: &Tab) -> bool {
        !self.closed_to_agents(tab)
    }

    /// A tab closes: keep in mind that it was closed to agents, for what still
    /// comes of it afterwards.
    pub(super) fn remember_unseen(&self, tab: &Tab) {
        if self.closed_to_agents(tab) {
            self.unseen_by_agents
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .insert(tab.id.clone());
        }
    }

    /// A handoff is over: the same for a tab's that is closed to agents.
    pub(super) fn remember_unseen_handoff(&self, handoff_id: &str, session_id: &str) {
        if self.unseen_tab(session_id) {
            self.unseen_by_agents
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .insert(handoff_id.to_string());
        }
    }

    fn remembered_unseen(&self, id: &str) -> bool {
        self.unseen_by_agents
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .contains(id)
    }

    /// Whether the tab of this id is closed to agents, or was when it closed.
    pub(crate) fn unseen_tab(&self, id: &str) -> bool {
        match self.tab(id).or_else(|| self.get(id).map(|s| s.tab.clone())) {
            Some(tab) => self.closed_to_agents(&tab),
            None => self.remembered_unseen(id),
        }
    }

    /// The same for the tab that a handoff waits in, or waited in.
    fn unseen_handoff(&self, id: &str) -> bool {
        match self.handoff_session(id) {
            Some(session_id) => self.unseen_tab(&session_id),
            None => self.remembered_unseen(id),
        }
    }

    /// Whether agents get nothing of a recording: its tab's profile is closed to
    /// them. That tab may be gone long since, and the profile closed after it.
    pub fn recording_closed(&self, recording: &RecordingInfo) -> bool {
        recording
            .of_profile()
            .is_some_and(|profile| !self.profiles.open_to_agents(profile))
    }

    /// A stop may return an earlier recording even after its tab has gone.
    pub(crate) fn recordings_closed(&self, id: &str) -> bool {
        self.unseen_tab(id)
            || self
                .recordings
                .any(|r| r.session_id == id && self.recording_closed(r))
    }

    /// Whether an observer of `function_id` that is none of the person's screens
    /// gets nothing of a call with this input: it is about a tab or a profile
    /// that agents may not use. One that names no tab and answers with several
    /// is hidden when any of them is.
    pub fn hidden_from_agents(&self, function_id: &str, input: &Value) -> bool {
        let named = |name: &str| input.get(name).and_then(Value::as_str);
        if matches!(function_id, HANDOFF_CONFIRM_ID | HANDOFF_ID)
            && let Some(id) = named("handoff_id")
            && self.unseen_handoff(id)
        {
            return true;
        }
        match function_id {
            SESSIONS_LIST_ID => {
                return self
                    .list_tabs()
                    .iter()
                    .any(|tab| self.closed_to_agents(tab));
            }
            // The recording may be gone by now, and its tab too.
            ON_RECORDING_CHANGED_FN => {
                return named("profile").is_some_and(|id| !self.profiles.open_to_agents(id));
            }
            RECORDING_LIST_ID | RECORDING_START_ID | RECORDING_STOP_ID => {
                let session = named("session_id");
                let of_it = |r: &RecordingInfo| session.is_none_or(|id| r.session_id == id);
                if self
                    .recordings
                    .any(|r| of_it(r) && self.recording_closed(r))
                {
                    return true;
                }
            }
            _ => {}
        }
        if named("session_id").is_some_and(|id| self.unseen_tab(id)) {
            return true;
        }
        if let Some(id) = named("recording_id") {
            return !self
                .recordings
                .any(|r| r.recording_id == id && !self.recording_closed(r));
        }
        match function_id {
            SESSIONS_START_ID | CLEAR_BROWSER_DATA_ID => {
                let incognito = input.get("incognito").and_then(Value::as_bool);
                self.profile_to_open(named("profile"), incognito.unwrap_or(false), true)
                    .is_err()
            }
            _ => false,
        }
    }

    /// Say whether agents may use a profile. Once they may not, the recordings
    /// of its tabs end. Return the tabs whose recording ended, too.
    pub async fn set_agents(
        &self,
        profile: &str,
        agents: bool,
    ) -> Result<(Profile, Vec<String>), String> {
        let closes = !agents && self.profiles.open_to_agents(profile);
        let changed = self.profiles.set_agents(profile, agents)?;
        let mut ended = Vec::new();
        if closes {
            let tabs = self.tabs_of(profile);
            for tab in &tabs {
                self.close_to_agents(&tab.id);
                self.previews.leave_all(&tab.id);
            }
            self.persist();
            for tab in tabs {
                if let Some(session) = self.get(&tab.id) {
                    session.asks().screens_only();
                    // The video peer can still see and operate the page without
                    // another call. Have each viewer connect again.
                    let viewers = {
                        let mut streams = session.streams.lock().await;
                        let viewers = std::mem::take(&mut *streams);
                        session.note_streams(&streams);
                        viewers
                    };
                    let close = viewers
                        .open
                        .values()
                        .map(|v| super::close_stream(v, "stopped"));
                    futures::future::join_all(close).await;
                    if self.end_recording(&session, None).await {
                        ended.push(tab.id.clone());
                    }
                }
            }
        }
        Ok((changed, ended))
    }

    /// The tab a waiting handoff belongs to.
    pub fn handoff_session(&self, handoff_id: &str) -> Option<String> {
        self.read_holds(|holds| holds.tab_of(handoff_id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chromium_left_behind_is_looked_for_in_every_profile() {
        let own = std::env::temp_dir().join(format!("browser-own-{}", uuid::Uuid::new_v4()));
        assert!(chromium_dirs_in(&own).is_empty());
        for id in ["a1", "b2"] {
            std::fs::create_dir_all(own.join(id)).unwrap();
        }
        let mut found = chromium_dirs_in(&own);
        found.sort();
        assert_eq!(found, [own.join("a1/chromium"), own.join("b2/chromium")]);
        std::fs::remove_dir_all(own).unwrap();
    }
}
