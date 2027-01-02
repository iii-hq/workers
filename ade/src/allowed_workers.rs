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

use crate::registrant::Registrant;

/// Where the list is set, as the settings page says it.
pub const SET_WITH: &str = "--allowed-ui-workers or III_CONSOLE_ALLOWED_UI_WORKERS";

/// The path every page of the ADE itself starts with. Nobody else gets it, on
/// the list or not.
const OWN_PATH: &str = "console";

/// Workers whose pages start with something else than their name.
const OTHER_PATHS: [(&str, &str); 2] = [("claude-code", "claude"), ("onboarding", "learn-iii")];

/// The list. Empty: only the console's own pages.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AllowedWorkers(Vec<AllowedWorker>);

#[derive(Debug, Clone, PartialEq, Eq)]
struct AllowedWorker {
    name: String,
    /// Exactly this one; any when absent.
    version: Option<String>,
}

impl AllowedWorkers {
    /// Whether an asset at `path` that `worker` registered is loaded; the
    /// reason why not otherwise.
    pub fn admit(&self, worker: &Registrant, path: &str) -> Result<(), String> {
        let name = worker.name.as_str();
        let owner = path.split('/').next().unwrap_or(path);
        if let Some(elsewhere) = &worker.elsewhere {
            return Err(elsewhere.clone());
        }
        if worker.own && owner == OWN_PATH {
            return Ok(());
        }
        if owner == OWN_PATH || (owner != name && !OTHER_PATHS.contains(&(name, owner))) {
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
            "not on this ADE's list of allowed workers".to_string()
        } else {
            format!(
                "runs {}, and this ADE allows {}",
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
        if version.is_some_and(|version| !is_whole_version(version)) {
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

/// Three numbers, and what may follow: `1.4.0`, `1.5.0-rc.1`, `1.5.0rc1`.
fn is_whole_version(version: &str) -> bool {
    let digits = |part: &str| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit());
    let mut parts = version.splitn(3, '.');
    let [Some(major), Some(minor), Some(rest)] = [parts.next(), parts.next(), parts.next()] else {
        return false;
    };
    digits(major)
        && digits(minor)
        && rest.starts_with(|c: char| c.is_ascii_digit())
        && rest
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || ".-+".contains(c))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn worker(name: &str, version: &str) -> Registrant {
        Registrant {
            name: name.to_string(),
            version: Some(version.to_string()),
            own: false,
            elsewhere: None,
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
            let own = Registrant {
                own: true,
                ..worker("my-ade", "1.0.0")
            };
            assert_eq!(list.admit(&own, "console/form.js"), Ok(()));
            assert!(list.admit(&own, "state/page.js").is_err());
            assert!(
                list.admit(&worker("state", "1.0.0"), "state/page.js")
                    .is_err()
            );
        }
    }

    #[test]
    fn no_entry_gives_the_ades_own_path_away() {
        let list = list("ade,console");
        for name in ["ade", "console"] {
            assert!(
                list.admit(&worker(name, "1.0.0"), "console/form.js")
                    .is_err()
            );
        }
    }

    #[test]
    fn a_name_counts_in_the_ades_namespace_only() {
        let list = list("state");
        for own in [false, true] {
            let namesake = Registrant {
                own,
                elsewhere: Some("is in the namespace 'b'".to_string()),
                ..worker("state", "1.0.0")
            };
            for path in ["state/page.js", "console/form.js"] {
                let refused = list.admit(&namesake, path);
                assert_eq!(refused, Err("is in the namespace 'b'".to_string()));
            }
        }
    }

    #[test]
    fn two_workers_have_a_path_of_another_name() {
        let list = list("claude-code,onboarding,claude");
        for (name, path) in OTHER_PATHS {
            assert_eq!(list.admit(&worker(name, "1.0.0"), path), Ok(()));
        }
        assert!(
            list.admit(&worker("onboarding", "1.0.0"), "claude/x.js")
                .is_err()
        );
        assert!(
            super::AllowedWorkers::default()
                .admit(&worker("claude-code", "1.0.0"), "claude/x.js")
                .is_err()
        );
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
            "state@1",
            "state@1.4",
            "state@1.4.x",
            "state@1..0",
            "[\"state\"]",
            "*",
        ] {
            assert!(text.parse::<AllowedWorkers>().is_err(), "{text}");
        }
    }
}
