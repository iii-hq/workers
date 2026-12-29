//! Which workers' pages the console loads.
//!
//! Without a list every connected worker's are loaded. With one only those of
//! the workers on it, whatever they ship: scripts, styles and modules. The
//! list is a decision of whoever starts the console, so it comes with the
//! start (`--allowed-ui-workers`, `III_CONSOLE_ALLOWED_UI_WORKERS`) and holds
//! until the next one: it is in no stored configuration, and no function
//! changes it. A list that can't be read stops the start.

use std::fmt;
use std::str::FromStr;

/// Where the list is set, as the settings page says it.
pub const SET_WITH: &str = "--allowed-ui-workers or III_CONSOLE_ALLOWED_UI_WORKERS";

/// The path every page of the console itself starts with, and the name its
/// worker has.
const OWN_PATH: &str = "console";
const OWN_NAME: &str = "ade";

/// The list. Empty: only the console's own pages.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AllowedWorkers(Vec<AllowedWorker>);

#[derive(Debug, Clone, PartialEq, Eq)]
struct AllowedWorker {
    name: String,
    /// Exactly this one; any when absent.
    version: Option<String>,
}

/// The worker behind an asset, as the engine names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registrant {
    pub name: String,
    pub version: Option<String>,
    /// In the console's own namespace.
    pub same_namespace: bool,
}

impl AllowedWorkers {
    /// Whether an asset at `path` that `worker` registered is loaded; the
    /// reason why not otherwise.
    pub fn admit(&self, worker: &Registrant, path: &str) -> Result<(), String> {
        let name = worker.name.as_str();
        let owner = path.split('/').next().unwrap_or(path);
        if name == OWN_NAME && owner == OWN_PATH && worker.same_namespace {
            return Ok(());
        }
        if owner != name {
            return Err(format!("'{path}' is not a path of the worker '{name}'"));
        }
        let mut versions = Vec::new();
        for entry in self.0.iter().filter(|entry| entry.name == name) {
            match &entry.version {
                None => return Ok(()),
                Some(version) if worker.version.as_ref() == Some(version) => return Ok(()),
                Some(version) => versions.push(version.as_str()),
            }
        }
        Err(if versions.is_empty() {
            "not on this console's list of allowed workers".to_string()
        } else {
            format!(
                "runs {}, and this console allows {}",
                worker.version.as_deref().unwrap_or("without a version"),
                versions.join(", ")
            )
        })
    }

    pub fn entries(&self) -> Vec<String> {
        self.0.iter().map(ToString::to_string).collect()
    }
}

impl fmt::Display for AllowedWorker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.version {
            Some(version) => write!(f, "{}@{version}", self.name),
            None => f.write_str(&self.name),
        }
    }
}

/// `state,kanban@1.4.0`; nothing at all is the empty list.
impl FromStr for AllowedWorkers {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        if text.trim().is_empty() {
            return Ok(Self::default());
        }
        text.split(',')
            .map(|entry| entry.trim().parse())
            .collect::<Result<_, _>>()
            .map(Self)
    }
}

impl FromStr for AllowedWorker {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        let (name, version) = match text.split_once('@') {
            Some((name, version)) => (name, Some(version)),
            None => (text, None),
        };
        let is_name = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || "-_".contains(c);
        if name.is_empty() || !name.chars().all(is_name) {
            return Err(format!(
                "'{text}' is no worker: write its name, or name@version, and commas between them"
            ));
        }
        let is_version = |c: char| c.is_ascii_alphanumeric() || ".-+".contains(c);
        if version.is_some_and(|version| {
            !version.starts_with(|c: char| c.is_ascii_digit()) || !version.chars().all(is_version)
        }) {
            return Err(format!(
                "'{text}' names no version: write it in full, such as {name}@1.4.0, or leave it out"
            ));
        }
        Ok(Self {
            name: name.to_string(),
            version: version.map(str::to_string),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn worker(name: &str, version: &str) -> Registrant {
        Registrant {
            name: name.to_string(),
            version: Some(version.to_string()),
            same_namespace: true,
        }
    }

    fn list(text: &str) -> AllowedWorkers {
        text.parse().expect("a list")
    }

    #[test]
    fn lets_in_the_workers_on_it_in_the_version_it_names() {
        let list = list("state, kanban@1.4.0,kanban@1.5.0-rc.1");
        assert_eq!(
            list.entries(),
            ["state", "kanban@1.4.0", "kanban@1.5.0-rc.1"]
        );
        assert_eq!(
            list.admit(&worker("state", "9.9.9"), "state/page.js"),
            Ok(())
        );
        for version in ["1.4.0", "1.5.0-rc.1"] {
            assert_eq!(
                list.admit(&worker("kanban", version), "kanban/x.css"),
                Ok(())
            );
        }
        let refused = list.admit(&worker("kanban", "1.4.1"), "kanban/x.css");
        assert!(refused.unwrap_err().contains("runs 1.4.1"));
        let unversioned = Registrant {
            version: None,
            ..worker("kanban", "")
        };
        assert!(list.admit(&unversioned, "kanban/x.css").is_err());
        assert!(
            list.admit(&worker("shell", "1.4.0"), "shell/page.js")
                .is_err()
        );
    }

    #[test]
    fn takes_the_name_and_the_path_together() {
        let list = list("state,kanban");
        assert!(
            list.admit(&worker("shell", "1.0.0"), "state/page.js")
                .is_err()
        );
        assert!(
            list.admit(&worker("state", "1.0.0"), "kanban/page.js")
                .is_err()
        );
        assert!(
            list.admit(&worker("state", "1.0.0"), "state-extra/page.js")
                .is_err()
        );
        assert!(
            list.admit(&worker("state", "1.0.0"), "console/form.js")
                .is_err()
        );
    }

    #[test]
    fn an_empty_list_leaves_the_consoles_own_pages() {
        for text in ["", "  "] {
            let list = list(text);
            assert_eq!(
                list.admit(&worker("ade", "1.0.0"), "console/form.js"),
                Ok(())
            );
            assert!(
                list.admit(&worker("state", "1.0.0"), "state/page.js")
                    .is_err()
            );
            assert!(
                list.admit(&worker("console", "1.0.0"), "console/form.js")
                    .is_err()
            );
            let elsewhere = Registrant {
                same_namespace: false,
                ..worker("ade", "1.0.0")
            };
            assert!(list.admit(&elsewhere, "console/form.js").is_err());
        }
    }

    #[test]
    fn what_cannot_be_read_is_an_error_and_never_no_list() {
        for text in [
            "state,,kanban",
            ",",
            "state;kanban",
            "state kanban",
            "State",
            "@1.0.0",
            "state@",
            "state@^1.0.0",
            "state@latest",
            "state@1.x x",
            "[\"state\"]",
            "*",
        ] {
            assert!(text.parse::<AllowedWorkers>().is_err(), "{text}");
        }
    }
}
