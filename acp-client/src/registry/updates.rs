//! What the person agreed may change between two releases.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::check;
use super::events::Change;
use super::page::{Page, Program, Way, without_query};
use super::record::{Version, Yes};
use super::unpack::Form;
use super::{Platform, Registry};
use crate::manager::Manager;
use crate::writer::now_ms;

pub(super) const DAY: i64 = 86_400_000;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Updates {
    pub enabled: bool,
    #[serde(default)]
    pub agreed: Option<Yes>,
    pub note: Option<String>,
    candidate: Option<Candidate>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Candidate {
    version: String,
    checksum: String,
    since_ms: i64,
}

impl Updates {
    pub fn clear_candidate(&mut self) {
        self.candidate = None;
        self.note = None;
    }

    /// Only the worker's clock counts. A different lock is a different
    /// download too, even when only a dependency changed.
    pub fn ready(&mut self, version: &str, checksum: &str, now: i64) -> bool {
        let same = self.candidate.as_ref().filter(|c| c.version == version);
        if let Some(c) = same.filter(|c| c.checksum == checksum && c.since_ms <= now) {
            return now.saturating_sub(c.since_ms) >= 3 * DAY;
        }
        self.note = same
            .filter(|c| c.checksum != checksum)
            .map(|_| format!("The checksum for {version} changed, so the three days start again."));
        self.candidate = Some(Candidate {
            version: version.into(),
            checksum: checksum.into(),
            since_ms: now,
        });
        false
    }
}

impl Manager {
    /// A person can see a new checksum between daily checks. Only a list
    /// fetched by this worker counts, never the fallback on disk.
    pub(super) async fn observe_updates(
        &self,
        list: &Registry,
        page: Option<&Page>,
    ) -> Result<(), String> {
        if !self.installed.is_read() {
            return Ok(());
        }
        let host = self.host().as_ref();
        let mut changes = Vec::new();
        for (id, versions) in self.installed.all(host).await? {
            if !versions.updates.enabled || versions.new.is_some() {
                continue;
            }
            let (Some(old), Some(agent)) = (&versions.now, list.agent(&id)) else {
                continue;
            };
            let mut state = versions.updates.clone();
            if !newer(&old.version, &agent.version) {
                state.clear_candidate();
            } else {
                let checksum = match agent.way(Platform::here()) {
                    Ok(Way::Download(d)) => d.sha256.as_deref(),
                    Ok(Way::Npm(_)) => page
                        .filter(|p| p.id == id)
                        .and_then(|p| p.program.as_ref()?.npm.as_ref())
                        .map(|npm| npm.list.as_str()),
                    Err(_) => {
                        state.clear_candidate();
                        None
                    }
                };
                if let Some(sum) = checksum {
                    state.ready(&agent.version, sum, now_ms());
                }
            }
            if versions.updates != state {
                changes.push((id, versions, state));
            }
        }
        if changes.is_empty() {
            return Ok(());
        }
        self.installed
            .change(host, Change::Candidate, |all| {
                for (id, before, state) in changes {
                    if let Some(current) = all.get_mut(&id)
                        && *current == before
                    {
                        current.updates = state;
                    }
                }
                Ok(())
            })
            .await
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Source {
    pub repository: Option<String>,
    pub npm: Option<NpmIdentity>,
    pub team: Option<String>,
    pub script: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct NpmIdentity {
    pub bin: BTreeMap<String, String>,
    pub scripts: BTreeSet<String>,
    pub hooks: Option<BTreeSet<String>>,
}

impl Source {
    pub fn permits(&self, new: &Self, mac: bool) -> bool {
        if self.repository != new.repository || self.script != new.script {
            return false;
        }
        // Nobody signs a script from npm: its package and `bin` say whose it is.
        let signed = self.npm.is_none() || !self.script;
        if mac && signed && (self.team.is_none() || self.team != new.team) {
            return false;
        }
        self.same_packages(new)
            && match (&self.npm, &new.npm) {
                (Some(old), Some(new)) => old
                    .hooks
                    .as_ref()
                    .zip(new.hooks.as_ref())
                    .is_some_and(|(old, new)| new.is_subset(old)),
                _ => true,
            }
    }

    pub fn same_packages(&self, new: &Self) -> bool {
        match (&self.npm, &new.npm) {
            (None, None) => true,
            (Some(old), Some(new)) => old.bin == new.bin && new.scripts.is_subset(&old.scripts),
            _ => false,
        }
    }
}

/// Only ordinary releases have an unambiguous order here.
fn release(version: &str) -> Option<[u64; 3]> {
    let core = version.strip_prefix('v').unwrap_or(version);
    let mut parts = core.split('.');
    let mut numbers = [0; 3];
    for number in &mut numbers {
        let part = parts.next()?;
        if (part.len() > 1 && part.starts_with('0')) || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        *number = part.parse().ok()?;
    }
    parts.next().is_none().then_some(numbers)
}

pub(super) fn newer(old: &str, new: &str) -> bool {
    matches!((release(old), release(new)), (Some(a), Some(b)) if a[0] == b[0] && b > a)
}

/// Keep the host and the whole repository path. Release tags and the
/// file's name can change. Unknown layouts require a person's review.
fn repository(address: &str) -> Option<&str> {
    if !check::is_address(address) || address.contains(['?', '#', '%']) {
        return None;
    }
    let path = address.strip_prefix("https://")?;
    if path.split('/').any(|part| matches!(part, "" | "." | "..")) {
        return None;
    }
    if let Some((repo, asset)) = path.split_once("/releases/download/")
        && repo.split('/').count() == 3
        && asset.split('/').count() == 2
    {
        return Some(repo);
    }
    let (parent, _) = path.rsplit_once('/')?;
    Some(parent)
}

fn same_address(old: &str, new: &str) -> bool {
    if old == new {
        return true;
    }
    let Some(repo) = repository(old) else {
        return false;
    };
    repository(new) == Some(repo) && repo.split('/').count() >= 3
}

pub(super) fn allowed(old: &Version, page: &Page, new: &Program) -> bool {
    let was = &old.program;
    // A library has no command: only the version iii's own program was made for
    // is of use, so a person says yes to each.
    if was.command.is_empty()
        || page.refusal.is_some()
        || !newer(&old.version, &page.version)
        || was.command != new.command
        || was.env != new.env
        || old
            .source
            .as_ref()
            .is_none_or(|s| s.repository != page.repository)
    {
        return false;
    }
    match (&was.npm, &new.npm) {
        (None, None) => {
            new.sha256.as_deref().is_some_and(check::is_sha256)
                && Form::of(&was.address) == Form::of(&new.address)
                && same_address(&was.address, &new.address)
                && was
                    .ends_at
                    .as_deref()
                    .zip(new.ends_at.as_deref())
                    .is_some_and(|(a, b)| same_address(&without_query(a), &without_query(b)))
        }
        (Some(a), Some(b)) => {
            let Some((name, from)) = check::npm_package(&a.package) else {
                return false;
            };
            check::is_sha256(&b.list)
                && check::npm_package(&b.package)
                    .is_some_and(|(package, to)| package == name && newer(from, to))
                && same_address(&was.address, &new.address)
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_release_must_move_forward_within_one_major_version() {
        assert!(newer("1.9.9", "1.10.0"));
        for version in ["1.9.9", "1.9.8", "2.0.0", "latest", "1.10.0-rc.1"] {
            assert!(!newer("1.9.9", version));
        }
    }

    // Prevents: an npm agent that never updates by itself on a Mac, and a
    // download there that does without a known signer.
    #[test]
    fn on_a_mac_only_a_script_from_npm_does_without_a_team() {
        let npm = NpmIdentity {
            bin: BTreeMap::new(),
            scripts: BTreeSet::new(),
            hooks: Some(BTreeSet::new()),
        };
        let source = |npm: Option<&NpmIdentity>, script, team: Option<&str>| Source {
            repository: None,
            npm: npm.cloned(),
            team: team.map(str::to_string),
            script,
        };
        let from_npm = source(Some(&npm), true, None);
        assert!(from_npm.permits(&from_npm, true));
        for unsigned in [source(None, true, None), source(Some(&npm), false, None)] {
            assert!(!unsigned.permits(&unsigned, true));
            assert!(unsigned.permits(&unsigned, false));
        }
        let signed = source(Some(&npm), false, Some("ABCDE12345"));
        assert!(signed.permits(&signed, true));
        assert!(!signed.permits(&source(Some(&npm), false, Some("OTHER12345")), true));
    }

    #[test]
    fn the_download_and_its_last_address_keep_the_same_repository() {
        let old = "https://github.com/one/tool/releases/download/v1/tool.zip";
        assert!(same_address(
            old,
            "https://github.com/one/tool/releases/download/v2/tool.zip"
        ));
        for changed in [
            "github.com/two/tool",
            "other.example/one/tool",
            "github.com/one/other",
        ] {
            assert!(!same_address(
                old,
                &format!("https://{changed}/releases/download/v2/tool.zip")
            ));
        }
    }
}
