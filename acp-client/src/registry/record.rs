//! The agents a person installed. It is in the worker's reserved part of the
//! state, not beside the programs: what lies in a folder doesn't decide what
//! starts.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use iii_sdk::protocol::Caller;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::check;
use super::events::{Change, Changed};
use super::own::{self, Adapter, Own};
use super::page::Program;
use super::seal::Seal;
use super::updates::{Source, Updates};
use crate::checked::Installed;
use crate::config::AgentEntry;
use crate::host::{Host, private_get, private_restore, private_set};
use crate::writer::now_ms;

pub(crate) const SCOPE: &str = "acp_client_installed";
/// One value for all: an install, a step back and a removal are one write each.
const KEY: &str = "agents";
/// Before the registry's id, so that none takes the key of a built-in agent.
pub(super) const PREFIX: &str = "reg-";

/// The versions of one agent. Each has a folder of its own.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Versions {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(super) revision: String,
    #[serde(default)]
    pub(super) updates: Updates,
    /// The one that starts.
    pub(super) now: Option<Version>,
    /// The one that started before it, to go back to.
    pub(super) before: Option<Version>,
    /// Installed, and nobody has seen it yet: it starts nowhere.
    pub(super) new: Option<Version>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Version {
    /// Older installs need one manual update to establish their source.
    #[serde(default)]
    pub(super) source: Option<Source>,
    #[serde(default)]
    pub(super) updated_from: Option<String>,
    pub(super) name: String,
    pub(super) version: String,
    /// As its page showed it.
    pub(super) program: Program,
    /// Of that page: which version a person means.
    pub(super) fingerprint: String,
    /// The name of its folder, beside those of the agent's other versions. No
    /// whole path: the project's folder can move.
    pub(super) folder: String,
    pub(super) seal: Seal,
    /// Who signed it, on a Mac.
    pub(super) signed: Option<String>,
    pub(super) installed_at_ms: i64,
    /// The yes to its page or, for an automatic update, to the switch.
    #[serde(default)]
    pub(super) agreed: Option<Yes>,
    /// The yes to its use in chats.
    #[serde(default)]
    pub(super) taken: Option<Yes>,
}

/// Who said yes and when, as iii tells it of the call. A record, and no proof
/// that it was a person.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Yes {
    pub at_ms: i64,
    /// The name of the worker or program whose connection the call came over,
    /// and that connection's id: iii's own words.
    pub worker: Option<String>,
    pub connection: Option<String>,
    /// The function the call was made from, as the caller says.
    pub function: Option<String>,
}

impl Yes {
    /// Of the call that is being answered: only in its handler's own future.
    pub(super) fn now() -> Yes {
        Yes::by(iii_sdk::current_invocation().and_then(|call| call.caller))
    }

    fn by(caller: Option<Caller>) -> Yes {
        let caller = caller.unwrap_or_default();
        Yes {
            at_ms: now_ms(),
            worker: caller.worker_name,
            connection: caller.worker_id,
            function: caller.function_id,
        }
    }
}

impl Versions {
    pub(super) fn all(&self) -> impl Iterator<Item = &Version> {
        self.now.iter().chain(&self.before).chain(&self.new)
    }

    /// The person saw the new one: it takes over. `damaged` is the folder of
    /// the one that starts, when it isn't what was installed any more: nothing
    /// to go back to.
    pub(super) fn take_over(&mut self, damaged: Option<&str>, yes: Yes) {
        let Some(mut new) = self.new.take() else {
            return;
        };
        new.taken = Some(yes);
        self.updates.clear_candidate();
        let old = self.now.replace(new);
        if old
            .as_ref()
            .is_some_and(|old| Some(old.folder.as_str()) == damaged)
        {
            return;
        }
        // Nor is the same version, installed once more.
        let repair = old.as_ref().zip(self.now.as_ref());
        if !repair.is_some_and(|(old, now)| old.is_same(now)) {
            self.before = old;
        }
    }

    /// Whether one of the two versions there are goes when the new one takes
    /// over: a repair leaves the one before alone.
    pub(super) fn has_to_drop_one(&self) -> bool {
        let repair = self.now.as_ref().zip(self.new.as_ref());
        self.before.is_some() && !repair.is_some_and(|(now, new)| now.is_same(new))
    }
}

impl Version {
    /// The same version, brought from the same files.
    fn is_same(&self, other: &Version) -> bool {
        self.version == other.version
            && self.program.sha256 == other.program.sha256
            && self.program.npm == other.program.npm
    }

    fn library(&self) -> &str {
        self.program.npm.as_ref().map_or("", |npm| &npm.package)
    }

    /// Whether it can start: a library is of use only to the agent of iii's
    /// `own` that needs this version of it.
    pub(super) fn can_start(&self, id: &str, own: &'static [Own]) -> bool {
        !self.program.command.is_empty()
            || own::find(own, id).is_some_and(|own| own.needs() == self.library())
    }

    /// The agent's entry, as if the person had written one.
    /// `agents`: the folder of all installed agents. None for a library that
    /// no agent of iii's `own` loads any more.
    pub(super) fn entry(&self, id: &str, agents: &Path, own: &'static [Own]) -> Option<AgentEntry> {
        let folder = agents.join(id).join(&self.folder);
        let mut env = self.program.env.clone();
        let (command, args, adapter) = match self.program.command.split_first() {
            Some((command, args)) => (folder.join(command), args.to_vec(), None),
            None => {
                let own = own::find(own, id)?;
                let adapter = Adapter::of(own, self.library(), agents);
                env.insert(own.at.into(), folder.display().to_string());
                let args = vec![adapter.at.display().to_string()];
                (PathBuf::from("node"), args, Some(adapter))
            }
        };
        Some(AgentEntry {
            key: key(id),
            name: self.name.clone(),
            command: command.display().to_string(),
            args,
            env,
            mode: None,
            cwd: None,
            disabled: false,
            builtin: false,
            installed: Some(Installed {
                folder,
                seal: self.seal.clone(),
                adapter,
            }),
            protocol: 1,
        })
    }
}

/// The key of the entry an agent of the registry gets.
pub(super) fn key(id: &str) -> String {
    format!("{PREFIX}{id}")
}

/// The folder of one agent's versions. None for an `id` that is no agent's:
/// whoever asks can have written anything there, a path too.
pub(super) fn folder_of(agents: &Path, id: &str) -> Option<PathBuf> {
    check::is_id(id).then(|| agents.join(id))
}

/// Whether `id` can become part of a harness's name.
pub(super) fn can_be_key(id: &str) -> bool {
    let harness = format!("{}{}", crate::config::HARNESS_PREFIX, key(id));
    crate::config::is_harness_id(&harness)
}

type All = BTreeMap<String, Versions>;

/// Whether each version is in a folder of its agent, by the names alone. This
/// worker writes no other; what starts and what is deleted goes by them.
fn stays_inside(all: &All) -> bool {
    let is_name =
        |name: &str| !name.contains('/') && check::inner_path(name).as_deref() == Some(name);
    all.iter()
        .all(|(id, versions)| check::is_id(id) && versions.all().all(|v| is_name(&v.folder)))
}

#[derive(Default)]
pub(crate) struct Record {
    /// None until it was read.
    held: Mutex<Option<All>>,
    /// One change at a time, each on what the last one stored.
    changing: tokio::sync::Mutex<()>,
    /// The state may hold something else than `held`: a write failed, and
    /// what was before could not be put back.
    unsure: AtomicBool,
    /// How often it could not be read, and whether another try is waiting.
    tries: AtomicU32,
    waits: AtomicBool,
}

impl Record {
    /// By the registry's id.
    pub(super) async fn all(&self, host: &dyn Host) -> Result<All, String> {
        if let Some(all) = self.held() {
            return Ok(all);
        }
        let _one = self.changing.lock().await;
        self.read(host).await
    }

    /// Stores what `change` makes of it, and gives what `change` gives. After
    /// an error the record is what it was; where that isn't sure, no folder
    /// may go (see [`Record::is_sure`]).
    pub(super) async fn change<T>(
        &self,
        host: &dyn Host,
        kind: Change,
        change: impl FnOnce(&mut All) -> Result<T, String>,
    ) -> Result<T, String> {
        let _one = self.changing.lock().await;
        let before = self.read(host).await?;
        let mut all = before.clone();
        let given = change(&mut all)?;
        all.retain(|_, versions| versions.all().next().is_some());
        let mut events = Vec::new();
        for (id, versions) in &mut all {
            let old = before.get(id);
            if old != Some(&*versions) {
                events.push(Changed::stored(id, kind, old, Some(versions)));
            }
        }
        for (id, old) in &before {
            if !all.contains_key(id) {
                events.push(Changed::stored(id, kind, Some(old), None));
            }
        }
        let value = serde_json::to_value(&all).map_err(|e| e.to_string())?;
        let stored = private_set(host, SCOPE, KEY, value.clone()).await;
        if let Err(error) = stored {
            // The state worker can have taken it, and only not have answered,
            // or not have written it to the disk.
            let before = serde_json::to_value(&before).map_err(|e| e.to_string())?;
            let back = private_restore(host, SCOPE, KEY, &value, &before).await;
            // Never cleared here: an earlier write can still be the one the
            // state has.
            if back.is_err() {
                self.unsure.store(true, Ordering::SeqCst);
            }
            return Err(format!("Could not save it: {error}"));
        }
        self.unsure.store(false, Ordering::SeqCst);
        self.hold(all);
        drop(_one);
        for event in events {
            event.emit(host).await;
        }
        Ok(given)
    }

    /// Whether what this worker holds is what the state has, so that a folder
    /// it doesn't name is nobody's.
    pub(super) fn is_sure(&self) -> bool {
        !self.unsure.load(Ordering::SeqCst)
    }

    pub(crate) fn is_read(&self) -> bool {
        self.held().is_some()
    }

    /// How long to wait before the next try to read it, longer each time.
    /// None while one waits already: there is never more than one.
    pub(crate) fn try_again(&self, first: Duration) -> Option<Duration> {
        if self.waits.swap(true, Ordering::SeqCst) {
            return None;
        }
        let tries = self.tries.fetch_add(1, Ordering::SeqCst).min(6);
        Some(first * 2_u32.pow(tries))
    }

    /// The try that waited begins.
    pub(crate) fn tries_now(&self) {
        self.waits.store(false, Ordering::SeqCst);
    }

    /// The caller holds `changing`.
    async fn read(&self, host: &dyn Host) -> Result<All, String> {
        if let Some(all) = self.held() {
            return Ok(all);
        }
        let all = match private_get(host, SCOPE, KEY).await? {
            // Not taken for an empty one: the next change would drop them all.
            Some(value) => {
                let all: All = serde_json::from_value(value)
                    .map_err(|e| format!("The record of installed agents can't be read: {e}"))?;
                if !stays_inside(&all) {
                    return Err(
                        "The record of installed agents names a folder that is none of theirs."
                            .into(),
                    );
                }
                all
            }
            None => All::new(),
        };
        self.hold(all.clone());
        Ok(all)
    }

    fn held(&self) -> Option<All> {
        let held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        held.clone()
    }

    fn hold(&self, all: All) {
        *self.held.lock().unwrap_or_else(PoisonError::into_inner) = Some(all);
    }

    /// The entries of the installed agents that start.
    pub(crate) async fn entries(
        &self,
        host: &dyn Host,
        agents: &Path,
        own: &'static [Own],
    ) -> Result<Vec<AgentEntry>, String> {
        let all = self.all(host).await?;
        let now =
            |(id, versions): (&String, &Versions)| versions.now.as_ref()?.entry(id, agents, own);
        Ok(all.iter().filter_map(now).collect())
    }
}

/// A folder nobody has yet for `version` of an agent under `agents`: one in
/// use stays as it is, also when the same version is installed once more.
pub(super) fn free_folder(agents: &Path, id: &str, version: &str) -> PathBuf {
    let of = |n: u32| match n {
        1 => agents.join(id).join(version),
        n => agents.join(id).join(format!("{version}-{n}")),
    };
    (1..)
        .map(of)
        .find(|folder| folder.symlink_metadata().is_err())
        .expect("some number is free")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_yes_says_who_iii_heard_it_from() {
        let yes = Yes::by(Some(Caller {
            worker_id: Some("c-1".into()),
            worker_name: Some("ade".into()),
            function_id: Some("ade::click".into()),
            ..Caller::default()
        }));
        assert_eq!(yes.worker.as_deref(), Some("ade"));
        assert_eq!(yes.connection.as_deref(), Some("c-1"));
        assert_eq!(yes.function.as_deref(), Some("ade::click"));
        assert!(yes.at_ms > 0);
        assert_eq!(Yes::by(None).worker, None);
    }

    #[test]
    fn a_folder_that_leads_out_is_no_folder_of_an_agent() {
        let all = |id: &str, folder: &str| -> All {
            let program = json!({"address": "", "ends_at": null, "size": null, "sha256": null,
                "folder": "", "command": [], "env": {}});
            let version = json!({"name": "", "version": "", "program": program,
                "fingerprint": "", "folder": folder, "seal": {"whole": "", "quick": ""},
                "signed": null, "installed_at_ms": 0});
            let versions = json!({"now": null, "before": version, "new": null});
            serde_json::from_value(json!({id: versions})).unwrap()
        };
        assert!(stays_inside(&all("made-up", "1.2.3-0123456789ab-2")));
        for folder in ["..", ".", "", "../other", "/tmp", "a/b"] {
            assert!(!stays_inside(&all("made-up", folder)), "{folder}");
        }
        assert!(!stays_inside(&all("../made-up", "1.2.3")));
    }
}
