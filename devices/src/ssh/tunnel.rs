//! One port of this machine's own address that leads to one of another
//! machine's own address, for as long as the `ssh` that holds it runs.

use std::net::TcpListener;
use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{ChildStdout, Command};
use tokio::sync::watch;
use tokio::task::JoinHandle;

use super::{Ssh, Why, last_of, no_start, quoted, why};

/// What the other side writes once `ssh` holds the port.
const HELD: &str = "iii-devices-port-held";
const HELD_WITHIN: Duration = Duration::from_secs(15);
const BEAT_EVERY: Duration = Duration::from_secs(10);

/// T3 Code's way to hold the line. A line that is lost in silence never ends for
/// the other side, and its SSH server keeps a connection until we close it. So
/// it counts ten seconds at a time since our last sign of life, and after a
/// minute ends its own connection (`$PPID`).
fn hold() -> String {
    format!(
        "trap n=0 USR1; n=0; echo {HELD}; exec 3<&0 >/dev/null 2>&1; \
         (while read -r _ <&3; do kill -USR1 $$; done; kill $$) & \
         while [ $n -lt 6 ]; do sleep 10; n=$((n+1)); done; kill $!; kill $PPID"
    )
}

pub struct Tunnel {
    pub port: u16,
    over: watch::Receiver<bool>,
    /// Holds the `ssh`; both end when this does.
    task: JoinHandle<()>,
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Tunnel {
    /// Lead to `port` there. Nobody may speak to our port before this returns:
    /// until `ssh` holds it, it can be anybody's.
    pub async fn open(ssh: &Ssh, port: u16) -> Result<Self, Why> {
        let free = TcpListener::bind("127.0.0.1:0").and_then(|l| l.local_addr());
        let ours = free.map_err(|_| Why::Broke)?.port();
        let mut command = ssh.command();
        for option in [
            "ExitOnForwardFailure=yes",
            // The person's settings could take our port away, and `ssh` would
            // still run the command that says it is held.
            "ClearAllForwardings=no",
            // A shared connection would outlive this process.
            "ControlMaster=no",
            "ControlPath=none",
            "ControlPersist=no",
            "ServerAliveInterval=10",
            "ServerAliveCountMax=3",
        ] {
            command.args(["-o", option]);
        }
        // `exec`, so that the SSH server and no shell is its parent there.
        let line = format!("exec sh -c {}", quoted(&hold()));
        command
            .args(["-T", "-L", &format!("127.0.0.1:{ours}:127.0.0.1:{port}")])
            .args(["--", &ssh.target, &line]);
        Self::hold(command, ours).await
    }

    async fn hold(mut command: Command, port: u16) -> Result<Self, Why> {
        // Only we hold the end it reads from: however this process ends, the
        // other side hears it.
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().map_err(|e| no_start(&e))?;
        let (Some(mut to), Some(from)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(Why::Broke);
        };
        let said = tokio::spawn(last_of(child.stderr.take()));
        let mut lines = BufReader::new(from).lines();
        let held = tokio::time::timeout(HELD_WITHIN, is_held(&mut lines)).await;
        if held != Ok(true) {
            let _ = child.kill().await;
            let said = tokio::time::timeout(Duration::from_secs(1), said).await;
            return Err(why(&said.ok().and_then(Result::ok).unwrap_or_default()));
        }
        let (tell, over) = watch::channel(false);
        let task = tokio::spawn(async move {
            // The other side closes its output after the marker. That is no end.
            let _from = lines;
            let mut beat = tokio::time::interval(BEAT_EVERY);
            loop {
                tokio::select! {
                    _ = child.wait() => break,
                    _ = beat.tick() => if to.write_all(b"\n").await.is_err() { break },
                }
            }
            let _ = child.kill().await;
            tell.send_replace(true);
        });
        Ok(Self { port, over, task })
    }

    pub fn is_over(&self) -> bool {
        *self.over.borrow() || self.over.has_changed().is_err()
    }

    /// Tells when it ends, without keeping it.
    pub fn watch(&self) -> watch::Receiver<bool> {
        self.over.clone()
    }
}

async fn is_held(lines: &mut Lines<BufReader<ChildStdout>>) -> bool {
    while let Ok(Some(line)) = lines.next_line().await {
        if line.trim_end() == HELD {
            return true;
        }
    }
    false
}
