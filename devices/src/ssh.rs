//! Running the system's own `ssh`, with this server's settings and keys. It
//! never asks anything: a host key nobody confirmed yet, or a password, is an
//! error with the next step in it.
//!
//! The options are T3 Code's. Nothing of this server is handed on: no agent, no
//! screen, and no ports but the one a [`Tunnel`] needs.

use std::io::ErrorKind;
use std::net::{IpAddr, UdpSocket};
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

use crate::source::Failure;

mod tunnel;

pub use tunnel::Tunnel;

/// `ssh` ends with this when it didn't get through itself.
const SSH_FAILED: i32 = 255;
/// So much of what it says about an error is read: the end of it.
const SAID: usize = 32 * 1024;

pub struct Ssh {
    program: PathBuf,
    /// An alias or `user@host`.
    target: String,
    port: Option<u16>,
    identity_file: Option<String>,
}

/// Why `ssh` didn't get through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    KeyUnknown,
    KeyChanged,
    LoginRefused,
    NoSuchName,
    NoAnswer,
    /// It got through, and then nothing more came.
    Broke,
    NoProgram,
    TooMuch,
}

impl Why {
    /// In words, for the machine a person calls `name`.
    pub fn failure(self, name: &str) -> Failure {
        let away = |why: String| Failure::Unreachable(why);
        let no = |why: String| Failure::Other(why);
        match self {
            Self::KeyUnknown => no(format!(
                "nobody confirmed the host key of the machine '{name}' yet; connect once with ssh \
                 from this server, check the key and accept it"
            )),
            Self::KeyChanged => no(format!(
                "the host key of the machine '{name}' is another one than before; if that is \
                 expected, remove the old one with `ssh-keygen -R`, then connect once with ssh \
                 from this server and check the new one"
            )),
            Self::LoginRefused => no(format!(
                "the machine '{name}' refused the login; ssh from this server has to get in with a \
                 key and without a question"
            )),
            Self::NoSuchName => no(format!(
                "this server finds no computer by the address of the machine '{name}'; check its \
                 address"
            )),
            Self::NoAnswer => away(format!(
                "the machine '{name}' doesn't answer; check that it is on, that its SSH server \
                 runs, and its address and port"
            )),
            Self::Broke => away(format!(
                "the SSH connection to the machine '{name}' broke; try again in a moment"
            )),
            Self::NoProgram => no("this server has no `ssh`; install the OpenSSH client".into()),
            Self::TooMuch => no(format!(
                "the machine '{name}' sent more than this worker reads"
            )),
        }
    }
}

/// Why a command there gave nothing.
#[derive(Debug, PartialEq, Eq)]
pub enum Broke {
    Ssh(Why),
    /// It ran and failed. What it said is for us to recognise, never passed on.
    Ended {
        code: i32,
        said: String,
    },
}

/// What this server's SSH settings make of the target.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Resolved {
    host: String,
    port: String,
    proxied: bool,
    /// They forward ports of their own, which `ssh` would open along with ours.
    pub forwards: bool,
}

/// One word for a shell, whatever is in it. `sshd` hands a line to the person's
/// own one: in fish, a backslash between single quotes means something.
pub fn quoted(text: &str) -> String {
    let mut word = String::from("'");
    for c in text.chars() {
        match c {
            '\'' => word.push_str(r#"'"'"'"#),
            '\\' => word.push_str(r#"'"\\"'"#),
            c => word.push(c),
        }
    }
    word.push('\'');
    word
}

impl Ssh {
    pub fn new(
        program: impl Into<PathBuf>,
        target: &str,
        port: Option<u16>,
        identity_file: Option<&str>,
    ) -> Self {
        Self {
            program: program.into(),
            target: target.to_string(),
            port,
            identity_file: identity_file.map(str::to_string),
        }
    }

    /// Everything before what a call adds.
    fn command(&self) -> Command {
        let mut ssh = Command::new(&self.program);
        ssh.kill_on_drop(true);
        for option in [
            "BatchMode=yes",
            // This server's settings may be more trusting.
            "StrictHostKeyChecking=yes",
            "ConnectTimeout=10",
            // An alias's own command or terminal must not take the session's place.
            "RemoteCommand=none",
            "RequestTTY=no",
            "ForwardAgent=no",
            "ForwardX11=no",
        ] {
            ssh.args(["-o", option]);
        }
        if let Some(port) = self.port {
            ssh.args(["-p", &port.to_string()]);
        }
        if let Some(file) = &self.identity_file {
            ssh.args(["-i", file]);
        }
        ssh
    }

    /// Run `line` in the machine's shell: what it wrote, at most `most` bytes.
    pub async fn run(
        &self,
        line: &str,
        input: Option<&[u8]>,
        limit: Duration,
        most: usize,
    ) -> Result<Vec<u8>, Broke> {
        let mut ssh = self.command();
        for option in [
            "ClearAllForwardings=yes",
            // Its time runs out, and others would hang on it.
            "ControlMaster=no",
            // A first install takes long; a line that is gone is noticed sooner.
            "ServerAliveInterval=15",
            "ServerAliveCountMax=3",
        ] {
            ssh.args(["-o", option]);
        }
        ssh.args(["--", &self.target, line]);
        run(ssh, input, limit, most).await
    }

    /// Ask `ssh` what it would do. Reaches nobody.
    pub async fn resolved(&self) -> Result<Resolved, Broke> {
        let mut ssh = self.command();
        ssh.args(["-G", "--", &self.target]);
        let said = run(ssh, None, Duration::from_secs(5), 1024 * 1024).await?;
        Ok(resolved(&String::from_utf8_lossy(&said)))
    }
}

async fn run(
    mut ssh: Command,
    input: Option<&[u8]>,
    limit: Duration,
    most: usize,
) -> Result<Vec<u8>, Broke> {
    let stdin = if input.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    };
    ssh.stdin(stdin)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = ssh.spawn().map_err(|e| Broke::Ssh(no_start(&e)))?;
    let (to, from, errors) = (child.stdin.take(), child.stdout.take(), child.stderr.take());
    let write = async {
        if let (Some(mut to), Some(input)) = (to, input) {
            // One that ended early says why by itself.
            let _ = to.write_all(input).await;
        }
    };
    let read = async {
        let mut out = Vec::new();
        if let Some(from) = from {
            let _ = from.take(most as u64 + 1).read_to_end(&mut out).await;
        }
        out
    };
    // Dropping the child ends it, when the time is over too.
    let all = async { tokio::join!(write, read, last_of(errors), child.wait()) };
    let Ok(((), out, said, ended)) = tokio::time::timeout(limit, all).await else {
        return Err(Broke::Ssh(Why::Broke));
    };
    if out.len() > most {
        return Err(Broke::Ssh(Why::TooMuch));
    }
    match ended.ok().and_then(|status| status.code()) {
        Some(0) => Ok(out),
        Some(SSH_FAILED) => Err(Broke::Ssh(why(&said))),
        Some(code) => Err(Broke::Ended { code, said }),
        None => Err(Broke::Ssh(Why::Broke)),
    }
}

fn no_start(error: &std::io::Error) -> Why {
    if error.kind() == ErrorKind::NotFound {
        Why::NoProgram
    } else {
        Why::Broke
    }
}

/// The end of what is said, read to the last so that nobody waits to say it.
async fn last_of(from: Option<impl AsyncRead + Unpin>) -> String {
    let mut said = Vec::new();
    let mut piece = [0; 4096];
    if let Some(mut from) = from {
        while let Ok(n) = from.read(&mut piece).await
            && n > 0
        {
            said.extend_from_slice(&piece[..n]);
            let over = said.len().saturating_sub(SAID);
            said.drain(..over);
        }
    }
    String::from_utf8_lossy(&said).into_owned()
}

/// Which failure `ssh` tells of, by the lines OpenSSH writes.
fn why(said: &str) -> Why {
    let any = |fits: &dyn Fn(&str) -> bool| said.lines().map(str::trim).any(fits);
    if any(&|l| l.contains("REMOTE HOST IDENTIFICATION HAS CHANGED")) {
        Why::KeyChanged
    } else if any(&|l| l == "Host key verification failed.") {
        Why::KeyUnknown
    } else if any(&|l| {
        l.contains(": Permission denied (")
            || l.contains(": No supported authentication methods")
            || l.ends_with(": Too many authentication failures")
    }) {
        Why::LoginRefused
    } else if any(&|l| l.starts_with("ssh: Could not resolve hostname ")) {
        Why::NoSuchName
    } else if any(&|l| l.starts_with("ssh: connect to host ")) {
        Why::NoAnswer
    } else {
        Why::Broke
    }
}

fn resolved(said: &str) -> Resolved {
    let mut found = Resolved::default();
    for line in said.lines() {
        let (key, value) = line.trim().split_once(' ').unwrap_or_default();
        match key {
            "hostname" => found.host = value.trim_matches(['[', ']']).to_string(),
            "port" => found.port = value.to_string(),
            "proxycommand" | "proxyjump" => found.proxied |= value != "none",
            "localforward" | "remoteforward" | "dynamicforward" => found.forwards = true,
            _ => {}
        }
    }
    found
}

impl Resolved {
    /// Whether it leads to this same machine. A port of our own that is
    /// forwarded, or a proxy, can lead to another.
    pub async fn is_here(&self) -> bool {
        if self.port != "22" || self.proxied || self.host.is_empty() {
            return false;
        }
        let found = tokio::net::lookup_host((self.host.as_str(), 22));
        let Ok(Ok(found)) = tokio::time::timeout(Duration::from_secs(2), found).await else {
            return false;
        };
        let addresses: Vec<IpAddr> = found.map(|a| a.ip().to_canonical()).collect();
        !addresses.is_empty() && addresses.into_iter().all(is_ours)
    }
}

/// Only an address of this machine's own can be listened on.
fn is_ours(address: IpAddr) -> bool {
    address.is_loopback() || UdpSocket::bind((address, 0)).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_way_ssh_fails_has_its_sentence() {
        for (said, is, says) in [
            (
                "No ED25519 host key is known for mac and you have requested strict checking.\r\n\
                 Host key verification failed.\r\n",
                Why::KeyUnknown,
                "connect once",
            ),
            (
                "@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @\n\
                 Host key verification failed.\n",
                Why::KeyChanged,
                "ssh-keygen -R",
            ),
            (
                "A banner\nme@mac: Permission denied (publickey,password).\n",
                Why::LoginRefused,
                "refused the login",
            ),
            (
                "Received disconnect from 192.0.2.1 port 22:2: Too many authentication failures\n",
                Why::LoginRefused,
                "refused the login",
            ),
            (
                "ssh: Could not resolve hostname mac: Name or service not known\n",
                Why::NoSuchName,
                "no computer",
            ),
            (
                "ssh: connect to host 192.0.2.1 port 22: Connection timed out\n",
                Why::NoAnswer,
                "doesn't answer",
            ),
            (
                "client_loop: send disconnect: Broken pipe",
                Why::Broke,
                "broke",
            ),
        ] {
            assert_eq!(why(said), is, "{said}");
            let told = is.failure("Mac mini").to_string();
            assert!(told.contains(says) && told.contains("Mac mini"), "{told}");
            assert!(!told.contains("192.0.2.1"), "{told}");
        }
    }

    #[test]
    fn a_word_for_the_shell_stays_one_word() {
        let word = "quotes ' \" ; \\ \\' $(echo expanded) $HOME\nnext line\\";
        let ran = std::process::Command::new("sh")
            .args(["-c", &format!("printf %s {}", quoted(word))])
            .output()
            .unwrap();
        assert_eq!(String::from_utf8(ran.stdout).unwrap(), word);
        // For fish, `\'` between single quotes would end no word.
        assert_eq!(quoted(r"a\b"), r#"'a'"\\"'b'"#);
    }

    #[tokio::test]
    async fn this_same_machine_is_known_and_a_way_through_it_is_another() {
        let here = |said: &str| {
            let found = resolved(said);
            async move { found.is_here().await }
        };
        assert!(here("user me\nhostname 127.0.0.1\nport 22\n").await);
        assert!(here("hostname ::1\nport 22\nproxycommand none\n").await);
        assert!(!here("hostname 192.0.2.1\nport 22\n").await);
        assert!(!here("hostname 127.0.0.1\nport 2222\n").await);
        assert!(!here("hostname 127.0.0.1\nport 22\nproxyjump bastion\n").await);
        assert!(!here("").await);
        assert!(resolved("remoteforward 8080 [localhost]:80\n").forwards);
        assert!(!resolved("forwardagent no\n").forwards);
    }
}
