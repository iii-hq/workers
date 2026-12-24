//! Git for a stranger's repository: nothing of it runs, git asks nobody
//! anything, and it goes to no other address than the one it was given.

use std::collections::BTreeSet;
use std::time::Duration;

use tokio::process::Command;
use url::{Host, Url};

use super::address::Address;
use super::failure::{Failure, Reason};
use crate::worktree::git::{At, QUICK, command};

/// Another address git goes to instead, for one process: a relay another
/// worker opens on this computer, which holds the login so that git does not.
/// Whoever knows `header` may use it, so nothing prints it, and git does not
/// write it down: the repository keeps the real address.
///
/// Nothing that can be called takes one: a clone with an account is to be a
/// function of its own, as permissions go by name.
pub struct Through {
    pub(super) address: String,
    pub(super) header: String,
    pub(super) transport: &'static str,
}

impl Through {
    /// `http` to one port of this very computer, and nothing else.
    // Nobody opens a relay yet: only the tests go this way.
    #[allow(dead_code)]
    pub fn relay(address: &str, header: &str) -> Option<Self> {
        let url = Url::parse(address).ok()?;
        let here = matches!(url.host(), Some(Host::Ipv4(ip)) if ip.octets() == [127, 0, 0, 1]);
        (url.scheme() == "http" && here && url.port().is_some()).then(|| Self {
            address: address.to_string(),
            header: header.to_string(),
            transport: "http",
        })
    }
}

/// Git's settings and environment for one clone.
pub struct Guard {
    settings: Vec<(String, String)>,
    environment: Vec<(&'static str, String)>,
}

/// From the worker's own environment, where that is passed on: they lead git
/// somewhere else.
const FORGOTTEN: [&str; 4] = [
    "GIT_CONFIG_PARAMETERS",
    "GIT_CURL_VERBOSE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
];

impl Guard {
    /// Reads the person's own settings in `at`: what they name is turned off
    /// by that name.
    pub async fn new(
        at: At<'_>,
        address: &Address,
        through: Option<&Through>,
    ) -> Result<Self, Failure> {
        let mut settings: Vec<(String, String)> = [
            // Hooks and templates the person set up for all repositories. A
            // hooks folder like `.githooks` would be the stranger's.
            ("core.hooksPath", "/dev/null"),
            ("init.templateDir", ""),
            ("core.fsmonitor", "false"),
            ("maintenance.auto", "false"),
            // The repository chooses the addresses of these.
            ("submodule.recurse", "false"),
            // Nor may the server name others.
            ("transfer.bundleURI", "false"),
            ("fetch.uriProtocols", ""),
            ("core.askPass", ""),
            ("credential.interactive", "false"),
        ]
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .to_vec();
        // `.gitattributes` picks the filters, and they run on its content.
        for name in names(at, "filter").await? {
            settings.push((format!("filter.{name}.smudge"), String::new()));
            settings.push((format!("filter.{name}.process"), String::new()));
            settings.push((format!("filter.{name}.required"), "false".into()));
        }
        for name in names(at, "hook").await? {
            settings.push((format!("hook.{name}.enabled"), "false".into()));
        }

        let ssh = asked(at, &["config", "--get", "core.sshCommand"]).await?;
        let ssh = ssh.as_deref().map(str::trim).filter(|ssh| !ssh.is_empty());
        let ssh = ssh.unwrap_or("ssh");
        let mut environment = vec![
            ("GIT_ALLOW_PROTOCOL", allowed(through).to_string()),
            ("GIT_ASKPASS", String::new()),
            ("SSH_ASKPASS_REQUIRE", "never".into()),
            ("GCM_INTERACTIVE", "never".into()),
            // Fails where it would ask, also for a key it does not know.
            (
                "GIT_SSH_COMMAND",
                format!("{ssh} -o BatchMode=yes -o StrictHostKeyChecking=yes"),
            ),
            ("GIT_LFS_SKIP_SMUDGE", "1".into()),
            ("GIT_PROGRESS_DELAY", "0".into()),
            ("LC_ALL", "C".into()),
            // Said, not left out: the person's settings can name a file too,
            // and what git goes to would be written there.
            ("GIT_TRACE2", "0".into()),
            ("GIT_TRACE2_EVENT", "0".into()),
            ("GIT_TRACE2_PERF", "0".into()),
        ];
        // Where the person's keys are, as in a terminal. No hook sees it.
        if let Ok(agent) = std::env::var("SSH_AUTH_SOCK") {
            environment.push(("SSH_AUTH_SOCK", agent));
        }
        if let Some(through) = through {
            let there = &through.address;
            for (key, value) in [
                // The whole address, so no shorter rule of the person's counts.
                (format!("url.{there}.insteadOf"), address.to_string()),
                // Not the person's headers, and this one nowhere else.
                ("http.extraHeader".into(), String::new()),
                (format!("http.{there}.extraHeader"), through.header.clone()),
                (format!("http.{there}.proxy"), String::new()),
                ("http.followRedirects".into(), "false".into()),
                // The relay has the login.
                ("credential.helper".into(), String::new()),
            ] {
                settings.push((key, value));
            }
        }
        let guard = Self {
            settings,
            environment,
        };
        if let Some(through) = through {
            // `http` is open now, so it has to be this one address.
            let args = ["ls-remote", "--get-url", &address.to_string()];
            let goes_to = guard.ask(at, &args, QUICK).await;
            if goes_to.as_deref().map(str::trim) != Some(through.address.as_str()) {
                return Err(Failure::new(
                    Reason::AddressRefused,
                    "Git's own settings on this computer lead this address somewhere else.",
                ));
            }
        }
        Ok(guard)
    }

    /// For git in `at.dir`, with `args`.
    pub fn command(&self, at: At<'_>, args: &[&str]) -> Result<Command, Failure> {
        let mut command = command(at).map_err(|e| Failure::failed(e.message))?;
        let traces = std::env::vars_os().map(|(name, _)| name);
        let traces = traces.filter(|name| name.to_string_lossy().starts_with("GIT_TRACE"));
        for name in traces.chain(FORGOTTEN.map(Into::into)) {
            command.env_remove(name);
        }
        person(&mut command);
        command.envs(self.environment.iter().map(|(key, value)| (key, value)));
        // Not as `-c`: a name can hold a `=`, and the command line is for
        // everybody on this computer to read.
        command.env("GIT_CONFIG_COUNT", self.settings.len().to_string());
        for (n, (key, value)) in self.settings.iter().enumerate() {
            command.env(format!("GIT_CONFIG_KEY_{n}"), key);
            command.env(format!("GIT_CONFIG_VALUE_{n}"), value);
        }
        command.args(args);
        Ok(command)
    }

    /// What a successful git printed.
    pub async fn ask(&self, at: At<'_>, args: &[&str], limit: Duration) -> Option<String> {
        let mut command = self.command(at, args).ok()?;
        let out = tokio::time::timeout(limit, command.output())
            .await
            .ok()?
            .ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    }
}

fn allowed(through: Option<&Through>) -> &'static str {
    through.map_or("https:ssh", |through| through.transport)
}

/// The names the person has settings for, as in `filter.<name>.smudge`.
async fn names(at: At<'_>, section: &str) -> Result<BTreeSet<String>, Failure> {
    let these = format!("^{section}\\..*\\.");
    let args = ["config", "--null", "--name-only", "--get-regexp", &these];
    let keys = asked(at, &args).await?.unwrap_or_default();
    let name = |key: &str| {
        let (_, rest) = key.split_once('.')?;
        rest.rsplit_once('.').map(|(name, _)| name.to_string())
    };
    Ok(keys.split_terminator('\0').filter_map(name).collect())
}

/// `None` when nothing is set. A git that cannot say is a reason to stop: what
/// it does not name could not be turned off.
async fn asked(at: At<'_>, args: &[&str]) -> Result<Option<String>, Failure> {
    let guard = Guard {
        settings: Vec::new(),
        environment: Vec::new(),
    };
    let mut command = guard.command(at, args)?;
    let out = tokio::time::timeout(QUICK, command.output()).await;
    let unread = || Failure::failed("git's settings on this computer cannot be read");
    let out = match out {
        Ok(Ok(out)) => out,
        Ok(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(Failure::failed("git is not installed"));
        }
        _ => return Err(unread()),
    };
    match out.status.code() {
        Some(0) => Ok(Some(String::from_utf8_lossy(&out.stdout).into_owned())),
        Some(1) => Ok(None),
        _ => Err(unread()),
    }
}

#[cfg(not(test))]
fn person(_: &mut Command) {}

#[cfg(test)]
thread_local! {
    static PERSON: std::cell::RefCell<Option<std::path::PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// Git settings a test wants the person to have, instead of the real ones.
#[cfg(test)]
pub fn set_person(settings: std::path::PathBuf) {
    PERSON.with(|person| *person.borrow_mut() = Some(settings));
}

#[cfg(test)]
fn person(command: &mut Command) {
    let settings = PERSON.with(|person| person.borrow().clone());
    command.env("GIT_CONFIG_NOSYSTEM", "1");
    command.env("GIT_CONFIG_GLOBAL", settings.unwrap_or("/dev/null".into()));
}

#[cfg(test)]
mod tests {
    use super::super::testing::cfg;
    use super::*;

    fn environment(command: &Command) -> std::collections::HashMap<String, String> {
        let text = |text: &std::ffi::OsStr| text.to_string_lossy().into_owned();
        let all = command.as_std().get_envs();
        all.filter_map(|(key, value)| Some((text(key), text(value?))))
            .collect()
    }

    #[tokio::test]
    async fn git_asks_nobody_and_goes_nowhere_else() {
        let dir = tempfile::tempdir().unwrap();
        let person = dir.path().join("person");
        let own = "[core]\n\tsshCommand = ssh -i mine\n[filter \"a.b=c\"]\n\tsmudge = x\n";
        std::fs::write(&person, own).unwrap();
        set_person(person);
        let cfg = cfg();
        let at = At {
            dir: dir.path(),
            cfg: &cfg,
        };
        let address = Address::parse("https://git.test/acme/web").unwrap();
        let guard = Guard::new(at, &address, None).await.unwrap();
        let env = environment(&guard.command(at, &["version"]).unwrap());
        assert_eq!(env["GIT_ALLOW_PROTOCOL"], "https:ssh");
        assert_eq!(
            (&*env["GIT_TERMINAL_PROMPT"], &*env["GIT_ASKPASS"]),
            ("0", "")
        );
        let ssh = "ssh -i mine -o BatchMode=yes -o StrictHostKeyChecking=yes";
        assert_eq!(env["GIT_SSH_COMMAND"], ssh);
        for trace in ["GIT_TRACE2", "GIT_TRACE2_EVENT", "GIT_TRACE2_PERF"] {
            assert_eq!(env[trace], "0");
        }
        let settings: Vec<_> = guard.settings.iter().map(|(key, _)| &**key).collect();
        for key in [
            "core.hooksPath",
            "filter.a.b=c.smudge",
            "filter.a.b=c.process",
        ] {
            assert!(settings.contains(&key), "{key}: {settings:?}");
        }

        // Another way in: only that one, and only for this.
        let relay = Through::relay("http://127.0.0.1:81/r/web", "X-Relay: s3cret").unwrap();
        let guard = Guard::new(at, &address, Some(&relay)).await.unwrap();
        let env = environment(&guard.command(at, &["version"]).unwrap());
        assert_eq!(env["GIT_ALLOW_PROTOCOL"], "http");
        for not_here in [
            "https://127.0.0.1:81/r",
            "http://127.0.0.1/r",
            "http://localhost:81/r",
            "http://127.0.0.2:81/r",
            "http://example.com:81/r",
            "http://127.0.0.1:81@example.com/r",
        ] {
            assert!(Through::relay(not_here, "").is_none(), "{not_here}");
        }
    }

    /// `http` is open for the relay, so nothing else may take its place.
    #[tokio::test]
    async fn a_rule_that_wins_over_the_relay_stops_the_clone() {
        let dir = tempfile::tempdir().unwrap();
        let person = dir.path().join("person");
        let own = "[url \"http://example.com/x\"]\n\tinsteadOf = https://git.test/acme/web\n";
        std::fs::write(&person, own).unwrap();
        set_person(person);
        let cfg = cfg();
        let at = At {
            dir: dir.path(),
            cfg: &cfg,
        };
        let address = Address::parse("https://git.test/acme/web").unwrap();
        let relay = Through::relay("http://127.0.0.1:81/r/web", "X-Relay: s3cret").unwrap();
        // Git takes the first of two that fit alike, and that is the person's.
        let refused = Guard::new(at, &address, Some(&relay)).await.err();
        assert_eq!(refused.unwrap().reason, Reason::AddressRefused);
    }
}
