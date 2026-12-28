//! Agents of iii's own whose maker has a library for Node instead of a
//! program. The library comes from npm once a person said yes to its page, and
//! is never part of iii. The program that loads it is iii's own, and part of
//! this worker, so both are always of the same version.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use sha2::{Digest, Sha256};

use super::npm::env_with;
use super::{Agent, Package};
use crate::before::Before;
use crate::cursor::GROK_BUILD;
use crate::key::Kept;
use crate::process::read_output;

/// The folder for the adapters, beside those of the agents. No agent's id
/// starts with a dot.
const ADAPTERS: &str = ".adapters";
/// And one for what they keep.
const KEPT: &str = ".kept";
const NODE_TIME: Duration = Duration::from_secs(10);

#[derive(Debug, PartialEq)]
pub struct Own {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub authors: &'static [&'static str],
    pub license: Option<&'static str>,
    pub website: Option<&'static str>,
    /// The library on npm, and the one version iii was tested with.
    pub package: (&'static str, &'static str),
    /// The oldest Node it runs on, major and minor.
    pub node: (u32, u32),
    /// iii's program for Node, in one file.
    pub adapter: &'static str,
    /// The variable that tells the adapter where the library was installed.
    pub at: &'static str,
    /// The variable that names a folder for the chats. It outlives the
    /// library's versions, and the adapter makes it.
    pub keeps: &'static str,
    /// Where its key is, when it needs one and can't keep it itself.
    pub key: Option<Kept>,
    /// What to know before the first message.
    pub before: Before,
    /// What else to know before a yes, one sentence each.
    pub notes: &'static [&'static str],
}

pub static OWN: &[Own] = std::slice::from_ref(&GROK_BUILD);

pub(super) fn find(own: &'static [Own], id: &str) -> Option<&'static Own> {
    own.iter().find(|own| own.id == id)
}

impl Own {
    /// What the adapter is told: the library is in `folder`.
    pub(super) fn env(&self, folder: &Path, agents: &Path) -> [(String, String); 2] {
        let kept = agents.join(KEPT).join(self.id);
        [(self.at, folder), (self.keeps, kept.as_path())]
            .map(|(name, folder)| (name.to_string(), folder.display().to_string()))
    }

    pub(super) fn agent(&'static self) -> Agent {
        let (package, version) = self.package;
        let text = |text: Option<&str>| text.map(str::to_string);
        Agent {
            id: self.id.into(),
            name: self.name.into(),
            version: version.into(),
            description: self.description.into(),
            authors: self.authors.iter().map(|a| a.to_string()).collect(),
            license: text(self.license),
            website: text(self.website),
            repository: None,
            icon: None,
            downloads: BTreeMap::new(),
            npm: Some(Package {
                name: package.into(),
                version: version.into(),
                launch: Default::default(),
                library: true,
            }),
            python: None,
            harness: None,
            own: Some(self),
        }
    }

    /// The one package it loads, as a page names it.
    pub(super) fn needs(&self) -> String {
        format!("{}@{}", self.package.0, self.package.1)
    }

    /// Whether the Node an agent would find on `agent_path` can run it. The
    /// error is for the person.
    pub(super) async fn fits(&self, agent_path: Option<&str>) -> Result<(), String> {
        let env = env_with(agent_path.unwrap_or_default(), &BTreeMap::new());
        let (node, at) = (Path::new("node"), std::env::temp_dir());
        let said = read_output(node, &["--version"], &env, &at, 1024, NODE_TIME, "").await;
        let said = said.unwrap_or_default();
        let found = said.trim().trim_start_matches('v');
        let mut numbers = found.split('.').map(|n| n.parse::<u32>().ok());
        let found_here = numbers.next().flatten().zip(numbers.next().flatten());
        if found_here.is_some_and(|here| here >= self.node) {
            return Ok(());
        }
        let ((major, minor), name) = (self.node, self.name);
        let found = match found_here {
            Some((major, minor)) => format!("This computer has {major}.{minor}."),
            None => "There is none on this computer.".into(),
        };
        Err(format!(
            "{name} needs Node.js {major}.{minor} or newer. {found}"
        ))
    }
}

/// An [`Own::adapter`] and where its file goes.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Adapter {
    /// Each text has a file of its own: another worker on the same folder can
    /// bring another version.
    pub(crate) at: PathBuf,
    text: &'static str,
    /// Why it can't load the library that is installed, for the person.
    pub(crate) refusal: Option<String>,
    pub(crate) key: Option<&'static Kept>,
    pub(crate) before: Before,
}

impl Adapter {
    /// `installed`: the library's package and version.
    pub(super) fn of(own: &'static Own, installed: &str, agents: &Path) -> Self {
        let sum = format!("{:x}", Sha256::digest(own.adapter));
        let needs = own.needs();
        let refusal = (installed != needs).then(|| {
            format!(
                "It needs {needs} now, and {installed} is installed. Install it again to go on."
            )
        });
        Self {
            at: (agents.join(ADAPTERS)).join(format!("{}-{}.mjs", own.id, &sum[..12])),
            text: own.adapter,
            refusal,
            key: own.key.as_ref(),
            before: own.before,
        }
    }

    /// Sees to it that the file is what this worker brought. One that is stays,
    /// so that a process that just starts can read it.
    pub(crate) fn put(&self) -> std::io::Result<()> {
        if std::fs::read(&self.at).is_ok_and(|text| text == self.text.as_bytes()) {
            return Ok(());
        }
        let folder = self.at.parent().unwrap_or(Path::new(""));
        std::fs::create_dir_all(folder)?;
        let mut file = tempfile::NamedTempFile::new_in(folder)?;
        file.write_all(self.text.as_bytes())?;
        file.persist(&self.at)?;
        Ok(())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    const MADE_UP: Own = Own {
        id: "made-up",
        name: "Made Up",
        description: "",
        authors: &[],
        license: None,
        website: None,
        package: ("@made/up", "1.0.0"),
        node: (22, 13),
        adapter: "// iii's\n",
        at: "III_MADE_UP",
        keeps: "III_MADE_UP_KEEPS",
        key: None,
        before: Before::NONE,
        notes: &[],
    };
    static OLD: Own = MADE_UP;

    #[tokio::test]
    async fn an_older_node_or_none_is_named() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().to_str().unwrap();
        let none = OLD.fits(Some(path)).await.unwrap_err();
        assert_eq!(
            none,
            "Made Up needs Node.js 22.13 or newer. There is none on this computer."
        );
        for (version, fits) in [
            ("v22.13.0", true),
            ("v22.12.9", false),
            ("v23.0.0", true),
            ("v24.1.0-nightly", true),
            ("v9.20.0", false),
            ("what?", false),
        ] {
            let node = dir.path().join("node");
            std::fs::write(&node, format!("#!/bin/sh\necho '{version}'\n")).unwrap();
            std::fs::set_permissions(&node, std::fs::Permissions::from_mode(0o755)).unwrap();
            let said = OLD.fits(Some(path)).await;
            assert_eq!(said.is_ok(), fits, "{version}: {said:?}");
        }
    }

    #[test]
    fn a_changed_adapter_is_put_right() {
        let dir = tempfile::tempdir().unwrap();
        let adapter = Adapter::of(&OLD, "@made/up@1.0.0", dir.path());
        assert_eq!(adapter.refusal, None);
        adapter.put().unwrap();
        assert_eq!(std::fs::read(&adapter.at).unwrap(), b"// iii's\n");
        std::fs::write(&adapter.at, "// another\n").unwrap();
        adapter.put().unwrap();
        assert_eq!(std::fs::read(&adapter.at).unwrap(), b"// iii's\n");
    }

    #[test]
    fn another_text_and_another_library_are_told_apart() {
        static NEWER: Own = Own {
            package: ("@made/up", "1.1.0"),
            adapter: "// newer\n",
            ..MADE_UP
        };
        let at = Path::new("/agents");
        let old = Adapter::of(&OLD, "@made/up@1.0.0", at);
        let new = Adapter::of(&NEWER, "@made/up@1.0.0", at);
        assert_ne!(old.at, new.at);
        let refusal = new.refusal.unwrap();
        assert!(refusal.contains("needs @made/up@1.1.0 now"), "{refusal}");
    }
}
