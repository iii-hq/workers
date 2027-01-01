//! What it takes to start an agent: its files were looked at.

use std::path::PathBuf;

use crate::cache::ProbeStatus;
use crate::config::AgentEntry;
use crate::host::Host;
use crate::key::Key;
use crate::registry::own::Adapter;
use crate::registry::seal::Seal;

/// Where a person installed an agent, and what the folder held then.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Installed {
    pub(crate) folder: PathBuf,
    pub(crate) seal: Seal,
    /// iii's own program for a library, which isn't among the files.
    pub(crate) adapter: Option<Adapter>,
    /// The package it came as from npm, without its version: what the
    /// installer wrote down, which neither the agent nor a project can choose.
    pub(crate) package: Option<String>,
}

/// Leave to start an agent's program. A `SpawnSpec` asks for one, and only
/// this module gives it, so that no place that starts an agent can leave
/// the look at its files out, or its key.
#[derive(Debug)]
pub struct Checked {
    /// What the process is given right after its `initialize`.
    pub(crate) key: Option<Key>,
}

/// Why an agent wasn't started, for the person, and what its row says then.
#[derive(Debug)]
pub(crate) struct Unstarted {
    pub(crate) why: String,
    /// `SignIn` where its key can't be read: a new sign-in, or a look into
    /// iii's secrets, puts that right.
    pub(crate) status: ProbeStatus,
}

impl Checked {
    /// [`Checked::without_key`], with the key of an agent that needs one. One
    /// nobody signed in to starts without, and says so itself.
    pub(crate) async fn of(entry: &AgentEntry, host: &dyn Host) -> Result<Checked, Unstarted> {
        let unstarted = |why, status| Unstarted { why, status };
        let checked = Checked::without_key(entry).await;
        let checked = checked.map_err(|why| unstarted(why, ProbeStatus::Failed))?;
        let Some(kept) = entry.kept_key() else {
            return Ok(checked);
        };
        match kept.read(host).await {
            Ok(key) => Ok(Checked { key }),
            Err(why) => {
                let why = format!("{} wasn't started. {why}", entry.name);
                Err(unstarted(why, ProbeStatus::SignIn))
            }
        }
    }

    /// At once for a program the person has of their own: iii doesn't know
    /// what it should look like. One iii installed has to be as it was then;
    /// the error is a sentence for the person.
    pub(crate) async fn without_key(entry: &AgentEntry) -> Result<Checked, String> {
        let Some(installed) = entry.installed.clone() else {
            return Ok(Checked { key: None });
        };
        let name = &entry.name;
        let adapter = installed.adapter.as_ref();
        if let Some(why) = adapter.and_then(|adapter| adapter.refusal.as_ref()) {
            return Err(format!("{name} wasn't started. {why}"));
        }
        let held = tokio::task::spawn_blocking(move || {
            let holds = installed.seal.holds(&installed.folder)?;
            if let Some(adapter) = installed.adapter.filter(|_| holds) {
                adapter.put()?;
            }
            Ok::<_, std::io::Error>(holds)
        });
        let held = held.await;
        match held.map_err(std::io::Error::other).flatten() {
            Ok(true) => Ok(Checked { key: None }),
            Ok(false) => Err(format!(
                "The files of {name} aren't the ones that were installed any more, so it wasn't started. They may be damaged, or {name} updated itself. Install it again to go on."
            )),
            Err(error) => Err(format!(
                "The files of {name} can't be read, so it wasn't started: {error}. Install it again to go on."
            )),
        }
    }

    /// For tests that start a program of their own.
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn unlooked() -> Checked {
        Checked { key: None }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn entry(installed: Option<Installed>) -> AgentEntry {
        let raw =
            serde_json::json!({"agents": {"made-up": {"name": "Made Up", "command": "/made/up"}}});
        let settings = crate::config::parse(&crate::config::RawConfig::from_value(&raw));
        AgentEntry {
            installed,
            ..settings.agents["made-up"].clone()
        }
    }

    #[tokio::test]
    async fn only_an_installed_agent_as_it_was_gets_leave() {
        assert!(Checked::without_key(&entry(None)).await.is_ok());

        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("files");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("agent"), "one").unwrap();
        let seal = Seal::of(&folder).unwrap();
        let entry = entry(Some(Installed {
            folder: folder.clone(),
            seal,
            adapter: None,
            package: None,
        }));
        assert!(Checked::without_key(&entry).await.is_ok());

        // Older Linux kernels count the time of a change in steps.
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(folder.join("agent"), "two").unwrap();
        let changed = Checked::without_key(&entry).await.unwrap_err();
        assert!(changed.contains("Made Up updated itself"), "{changed}");
        assert!(changed.ends_with("Install it again to go on."), "{changed}");

        std::fs::remove_dir_all(&folder).unwrap();
        let gone = Checked::without_key(&entry).await.unwrap_err();
        assert!(gone.contains("can't be read"), "{gone}");
        assert!(gone.ends_with("Install it again to go on."), "{gone}");
    }
}
