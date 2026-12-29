//! pi runs its tools without asking and has no mode that asks. In a chat that
//! asks, it starts with an extension that does. pi-acp takes no arguments for
//! pi, so it starts a program of ours in pi's place, which adds the extension.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use tempfile::TempDir;
use tokio::time::{Instant, sleep};

use crate::config::AgentEntry;
use crate::probe;

pub(crate) mod bridge;
mod dialog;
mod events;
mod models;
pub(crate) use models::learn;
mod turn;

/// Only a detected entry. A person's own command always speaks ACP.
pub(crate) fn direct(entry: &AgentEntry) -> bool {
    entry.builtin && entry.key == "pi" && std::path::Path::new(&entry.command).ends_with("pi")
}

/// The entry itself takes no arguments, so sign-in opens pi's terminal.
pub(crate) fn args(spec: &crate::process::SpawnSpec<'_>) -> Vec<String> {
    let mut args = vec!["--mode".into(), "rpc".into()];
    if spec.session.is_none() {
        args.extend(["--offline".into(), "--no-session".into()]);
    }
    if let Some(file) = spec.env.get(ASKS) {
        args.extend(["--extension".into(), file.clone()]);
    }
    args
}

/// The program pi-acp starts as pi.
const PI_ACP_COMMAND: &str = "PI_ACP_PI_COMMAND";
/// The same as it was, for the program of ours.
const COMMAND: &str = "III_PI_COMMAND";
/// The extension's file.
const ASKS: &str = "III_PI_ASKS";

const EXTENSION: &str = include_str!("pi/asks.ts");

#[cfg(not(windows))]
mod starter {
    pub const PI: &str = "pi";
    pub const NAME: &str = "pi";
    pub const TEXT: &str =
        "#!/bin/sh\nexec \"$III_PI_COMMAND\" \"$@\" --extension \"$III_PI_ASKS\"\n";
}
#[cfg(windows)]
mod starter {
    pub const PI: &str = "pi.cmd";
    pub const NAME: &str = "pi.cmd";
    pub const TEXT: &str = "@\"%III_PI_COMMAND%\" %* --extension \"%III_PI_ASKS%\"\r\n";
}

/// The files one process of pi starts with; they go with it.
pub(crate) struct Asks {
    folder: TempDir,
}

impl Asks {
    pub(crate) fn for_entry(
        entry: &AgentEntry,
        env: &mut BTreeMap<String, String>,
    ) -> std::io::Result<Asks> {
        if direct(entry) {
            Self::write(env)
        } else {
            Self::prepare(env)
        }
    }

    /// Writes the files and points `env` at them.
    fn prepare(env: &mut BTreeMap<String, String>) -> std::io::Result<Asks> {
        let asks = Self::write(env)?;
        let starter = asks.folder.path().join(starter::NAME);
        std::fs::write(&starter, starter::TEXT)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&starter, std::fs::Permissions::from_mode(0o700))?;
        }
        let own = env.insert(PI_ACP_COMMAND.into(), starter.display().to_string());
        let own = own.unwrap_or_else(|| starter::PI.into());
        env.insert(COMMAND.into(), own);
        Ok(asks)
    }

    fn write(env: &mut BTreeMap<String, String>) -> std::io::Result<Asks> {
        let asks = Asks {
            folder: probe::temp_folder()?,
        };
        std::fs::write(asks.extension(), EXTENSION)?;
        env.insert(ASKS.into(), asks.extension().display().to_string());
        Ok(asks)
    }

    fn extension(&self) -> PathBuf {
        self.folder.path().join("asks.ts")
    }

    /// False when pi, with a session open, does not say within `limit` that it
    /// has the extension: it would ask nobody.
    pub(crate) async fn loaded(&self, limit: Duration) -> bool {
        let sign = self.folder.path().join("asks.ts.loaded");
        let end = Instant::now() + limit;
        while !sign.exists() {
            if Instant::now() >= end {
                return false;
            }
            sleep(Duration::from_millis(50)).await;
        }
        true
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::process::Command;

    use super::*;

    #[test]
    fn the_program_in_pis_place_starts_pi_with_the_extension() {
        let own = tempfile::tempdir().unwrap();
        let pi = own.path().join("my pi");
        std::fs::write(&pi, "#!/bin/sh\nprintf '%s\\n' \"$@\"\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&pi, std::fs::Permissions::from_mode(0o700)).unwrap();
        let mut env = BTreeMap::from([(PI_ACP_COMMAND.to_string(), pi.display().to_string())]);
        let asks = Asks::prepare(&mut env).unwrap();
        let printed = Command::new(&env[PI_ACP_COMMAND])
            .args(["--mode", "rpc", "--session", "/a b.jsonl"])
            .envs(&env)
            .output()
            .unwrap();
        let printed = String::from_utf8(printed.stdout).unwrap();
        let extension = asks.extension().display().to_string();
        let wanted = ["--mode", "rpc", "--session", "/a b.jsonl", "--extension"];
        let args: Vec<&str> = printed.lines().collect();
        assert_eq!(args[..5], wanted);
        assert_eq!(args[5..], [extension.as_str()]);
        let folder = asks.folder.path().to_path_buf();
        drop(asks);
        assert!(!folder.exists());

        let mut env = BTreeMap::new();
        let _asks = Asks::prepare(&mut env).unwrap();
        assert_eq!(env[COMMAND], "pi");
    }
}
