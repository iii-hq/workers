//! Git for a stranger's repository: nothing of it runs, git asks nobody
//! anything, and it goes to no other address than the one it was given.

use std::collections::BTreeSet;
use std::io::{self, ErrorKind};
use std::process::Stdio;

use tokio::io::AsyncReadExt;
use tokio::process::Command;
use url::{Host, Url};

use super::address::Address;
use super::failure::{Failure, Reason};
use super::hosts;
use crate::worktree::git::{At, QUICK, command};

/// Another address git goes to instead, for one process: a relay another
/// worker opens on this computer, which holds the login so that git does not.
/// Whoever knows `header` may use it, so nothing prints it, and git does not
/// write it down: the repository keeps the real address.
///
/// No call can name one: a clone with an account is a function of its own, as
/// permissions go by name, and opens the relay itself.
pub struct Through {
    pub(super) address: String,
    pub(super) header: String,
    pub(super) transport: &'static str,
}

impl Through {
    /// `http` to one port of this very computer, and nothing else.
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

/// Where git goes for an address, by the person's own rules (`insteadOf`), if
/// that is `https`: only there git itself says that the server leads elsewhere.
pub struct Goal {
    pub address: Address,
    /// It is another than the one that was asked for. A rule can have a login
    /// in it, or a secret in the path: nothing of it is shown.
    pub rewritten: bool,
}

/// What git answers to `rev-parse --git-dir` in the top folder of a
/// repository. For one around it, it gives a path.
pub fn is_here(answer: Option<&str>) -> bool {
    answer.is_some_and(|answer| answer.trim_end() == ".git")
}

/// Git's settings and environment for one clone.
pub struct Guard {
    settings: Vec<(String, String)>,
    environment: Vec<(&'static str, String)>,
}

/// From the worker's own environment, where that is passed on: they lead git
/// somewhere else.
pub(super) const FORGOTTEN: [&str; 4] = [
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
            // Where a server leads is looked at first, see `redirect`.
            ("http.followRedirects", "false"),
            // No name in it stands for `.git` on any system.
            ("core.protectHFS", "true"),
            ("core.protectNTFS", "true"),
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
            ("GIT_SSH_COMMAND", guarded(ssh)),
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
            // Nor does the way there lead over a proxy of the environment.
            environment.push(("no_proxy", "127.0.0.1".into()));
            environment.push(("NO_PROXY", "127.0.0.1".into()));
            let there = &through.address;
            for (key, value) in [
                // The whole address, so no shorter rule of the person's counts.
                (format!("url.{there}.insteadOf"), address.to_string()),
                // Not the person's headers, and this one nowhere else.
                ("http.extraHeader".into(), String::new()),
                (format!("http.{there}.extraHeader"), through.header.clone()),
                (format!("http.{there}.proxy"), String::new()),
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
        // An older git ignores all of this without a word.
        let ours = guard.ask(at, &["config", "--get", "core.hooksPath"]).await;
        if ours.as_deref().map(str::trim) != Some("/dev/null") {
            return Err(Failure::failed("git 2.31 or newer is needed"));
        }
        if let Some(through) = through {
            // `http` is open now, so it has to be this one address.
            if guard.goes_to(at, address).await.as_ref() != Some(&through.address) {
                return Err(Failure::new(
                    Reason::AddressRefused,
                    "Git's own settings on this computer lead this address somewhere else.",
                ));
            }
        }
        Ok(guard)
    }

    /// As git would tell the server it connects to.
    async fn goes_to(&self, at: At<'_>, address: &Address) -> Option<String> {
        let args = ["ls-remote", "--get-url", &address.to_string()];
        let to = self.ask(at, &args).await?;
        Some(to.trim().to_string())
    }

    /// Whether git may go there, by `repositories.hosts`.
    pub async fn may_go(&self, at: At<'_>, address: &Address) -> Result<(), Failure> {
        hosts::led(self.goes_to(at, address).await.as_deref(), at.cfg)
    }

    /// From now on git follows no redirect there.
    pub async fn goal(&mut self, at: At<'_>, address: &Address) -> Option<Goal> {
        let to = self.goes_to(at, address).await?;
        // By the whole address: a setting of the person's for that server would
        // win over one for all.
        if to.starts_with("http") {
            let key = format!("http.{to}.followRedirects");
            self.settings.push((key, "false".into()));
        }
        let goal = Address::parse(&to).ok().filter(Address::is_https)?;
        Some(Goal {
            address: goal,
            rewritten: to != address.to_string(),
        })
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
        // Where there is no repository, not the one around it. Git splits this
        // at every `:`, so [`is_here`] has the last word.
        if let Some(around) = at.dir.parent() {
            command.env("GIT_CEILING_DIRECTORIES", around);
        }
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

    /// Asks the server once more, only to see where it leads: git prints its
    /// answers, but not their content and no login.
    pub fn look(&self, at: At<'_>, address: &str) -> Result<Command, Failure> {
        let mut command = self.command(at, &["ls-remote", "--", address, "HEAD"])?;
        command
            .env("GIT_TRACE_CURL", "1")
            .env("GIT_TRACE_CURL_NO_DATA", "1")
            .env("GIT_TRACE_REDACT", "1");
        Ok(command)
    }

    /// What a successful git printed.
    pub async fn ask(&self, at: At<'_>, args: &[&str]) -> Option<String> {
        let (code, text) = printed(self.command(at, args).ok()?).await.ok()?;
        (code == Some(0)).then_some(text)
    }
}

/// How git ended, and what it printed. More than so much is an error.
async fn printed(mut command: Command) -> io::Result<(Option<i32>, String)> {
    const MOST: u64 = 1 << 20;
    let mut child = command.stderr(Stdio::null()).spawn()?;
    let run = async {
        let mut text = Vec::new();
        if let Some(stdout) = child.stdout.take() {
            stdout.take(MOST).read_to_end(&mut text).await?;
        }
        if text.len() as u64 == MOST {
            return Err(io::Error::other("git says more than it should"));
        }
        let code = child.wait().await?.code();
        io::Result::Ok((code, text))
    };
    let ran = tokio::time::timeout(QUICK, run).await;
    let (code, text) = ran.unwrap_or_else(|_| Err(ErrorKind::TimedOut.into()))?;
    Ok((code, String::from_utf8_lossy(&text).into_owned()))
}

/// `ssh` as the person has it, but it fails where it would ask, also for a key it
/// does not know, and hands neither their login nor a port on to anybody. Of what
/// it is told twice it keeps the first, so this comes right behind the program.
/// Only `-A` and `-K` count wherever they stand, until `-a` and `-k`.
fn guarded(ssh: &str) -> String {
    const OURS: &str = "-o BatchMode=yes -o StrictHostKeyChecking=yes -o ForwardAgent=no \
                        -o GSSAPIDelegateCredentials=no -o ClearAllForwardings=yes \
                        -o PermitLocalCommand=no";
    // A program of another name does with them what it wants.
    let (program, rest) = ssh.split_at(end_of_ssh(ssh).unwrap_or(ssh.len()));
    format!("{program} {OURS}{rest} -a -k")
}

/// Where the word ends that names the program `ssh`, as a shell reads it.
fn end_of_ssh(command: &str) -> Option<usize> {
    let (mut word, mut quote) = (String::new(), None);
    for (at, c) in command.char_indices().chain([(command.len(), ' ')]) {
        match quote {
            Some(end) if c == end => quote = None,
            None if matches!(c, '\'' | '"') => quote = Some(c),
            None if c.is_whitespace() => {
                let name = word.rsplit(['/', '\\']).next().unwrap_or_default();
                if matches!(&*name.to_ascii_lowercase(), "ssh" | "ssh.exe") {
                    return Some(at);
                }
                word.clear();
            }
            _ => word.push(c),
        }
    }
    None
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
    match printed(guard.command(at, args)?).await {
        Ok((Some(0), text)) => Ok(Some(text)),
        Ok((Some(1), _)) => Ok(None),
        Err(e) if e.kind() == ErrorKind::NotFound => Err(Failure::failed("git is not installed")),
        _ => Err(Failure::failed(
            "git's settings on this computer cannot be read",
        )),
    }
}

#[cfg(not(test))]
pub(super) fn person(_: &mut Command) {}

#[cfg(test)]
thread_local! {
    static PERSON: std::cell::RefCell<Option<std::path::PathBuf>> = const { std::cell::RefCell::new(None) };
    /// For a test on a computer without git.
    pub static NO_GIT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Git settings a test wants the person to have, instead of the real ones.
#[cfg(test)]
pub fn set_person(settings: std::path::PathBuf) {
    PERSON.with(|person| *person.borrow_mut() = Some(settings));
}

#[cfg(test)]
pub(super) fn person(command: &mut Command) {
    if NO_GIT.get() {
        command.env("PATH", "/nowhere");
    }
    // Every computer can make an address up now, so none depends on its names.
    command.env("EMAIL", "made-up@example.com");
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

    // Prevents: a setting of the person's for ssh that wins over the clone's.
    #[test]
    fn what_ssh_is_told_for_a_clone_comes_first() {
        for (ssh, program, rest) in [
            ("ssh", "ssh", ""),
            (
                "ssh -A -o StrictHostKeyChecking=no",
                "ssh",
                " -A -o StrictHostKeyChecking=no",
            ),
            (
                "env A='b c' /usr/bin/ssh -v",
                "env A='b c' /usr/bin/ssh",
                " -v",
            ),
            (
                r#""C:\Program Files\OpenSSH\ssh.exe" -v"#,
                r#""C:\Program Files\OpenSSH\ssh.exe""#,
                " -v",
            ),
            // Not a word of its own, and a program nobody knows.
            ("my-ssh -i ~/.ssh/id", "my-ssh -i ~/.ssh/id", ""),
        ] {
            let told = guarded(ssh);
            let ours = format!("{program} -o BatchMode=yes -o StrictHostKeyChecking=yes ");
            assert!(told.starts_with(&ours), "{told}");
            assert!(told.ends_with(&format!("=no{rest} -a -k")), "{told}");
        }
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
        let ssh = &env["GIT_SSH_COMMAND"];
        assert!(ssh.starts_with("ssh -o BatchMode=yes"), "{ssh}");
        assert!(ssh.ends_with(" -i mine -a -k"), "{ssh}");
        for no in [
            "StrictHostKeyChecking=yes",
            "ForwardAgent=no",
            "GSSAPIDelegateCredentials=no",
            "ClearAllForwardings=yes",
            "PermitLocalCommand=no",
        ] {
            assert!(ssh.contains(no), "{ssh}");
        }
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

    /// A folder without a repository is not the one around it.
    #[tokio::test]
    async fn git_does_not_fall_through_to_a_repository_around() {
        let dir = tempfile::tempdir().unwrap();
        let around = dir.path().canonicalize().unwrap();
        super::super::testing::sh(&around, &["init", "-q"]);
        let place = around.join("place");
        std::fs::create_dir(&place).unwrap();
        let cfg = cfg();
        let at = At {
            dir: &place,
            cfg: &cfg,
        };
        let address = Address::parse("https://git.test/acme/web").unwrap();
        let guard = Guard::new(at, &address, None).await.unwrap();
        assert_eq!(guard.ask(at, &["rev-parse", "--git-dir"]).await, None);
        super::super::testing::sh(&place, &["rev-parse", "--git-dir"]);
    }

    /// Git takes the folder's name for two, and looks further up.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_colon_in_a_folders_name_does_not_open_the_one_around_either() {
        let dir = tempfile::tempdir().unwrap();
        let around = dir.path().canonicalize().unwrap();
        super::super::testing::sh(&around, &["init", "-q"]);
        let place = around.join("a:b/place");
        std::fs::create_dir_all(&place).unwrap();
        let cfg = cfg();
        let at = At {
            dir: &place,
            cfg: &cfg,
        };
        let address = Address::parse("https://git.test/acme/web").unwrap();
        let guard = Guard::new(at, &address, None).await.unwrap();
        let ask = ["rev-parse", "--git-dir"];
        let other = guard.ask(at, &ask).await;
        assert!(other.is_some() && !is_here(other.as_deref()), "{other:?}");
        super::super::testing::sh(&place, &["init", "-q"]);
        assert!(is_here(guard.ask(at, &ask).await.as_deref()));
    }

    #[tokio::test]
    async fn the_goal_is_where_the_persons_rules_lead() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = cfg();
        let at = At {
            dir: dir.path(),
            cfg: &cfg,
        };
        let person = dir.path().join("person");
        let rule = |to: &str, from: &str| format!("[url \"{to}\"]\n\tinsteadOf = {from}\n");
        let rules = [
            rule("https://u:hunter2@mirror.test/gh/", "https://github.com/"),
            rule("ssh://git@inside.test/", "https://inside.test/"),
            rule("https://git.test/", "git@git.test:"),
        ];
        std::fs::write(&person, rules.concat()).unwrap();
        set_person(person);
        let goal = async |text: &str| {
            let address = Address::parse(text).unwrap();
            let mut guard = Guard::new(at, &address, None).await.unwrap();
            let goal = guard.goal(at, &address).await;
            // For the very address, or a setting for that server would win.
            let all = guard.settings.iter().filter(|(_, value)| value == "false");
            let own = all.filter(|(key, _)| key.ends_with("/web.followRedirects"));
            assert_eq!(own.count(), usize::from(goal.is_some()), "{text}");
            goal.map(|goal| (goal.address.to_string(), goal.rewritten))
        };
        let mirror = ("https://mirror.test/gh/acme/web".to_string(), true);
        assert_eq!(goal("https://github.com/acme/web").await, Some(mirror));
        let same = ("https://other.test/acme/web".to_string(), false);
        assert_eq!(goal("https://other.test/acme/web").await, Some(same));
        // What counts is how git gets there, not how it was written.
        assert_eq!(goal("https://inside.test/acme/web").await, None);
        let https = ("https://git.test/acme/web".to_string(), true);
        assert_eq!(goal("git@git.test:acme/web").await, Some(https));
    }
}
