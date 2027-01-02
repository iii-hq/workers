//! One open shell per emulator that is driven. Starting `adb` for every move of
//! a finger would be far too slow; in an open shell each line takes as long as
//! `input` does. Lines run in order, each answers when it ran.

use std::collections::HashMap;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use iii_device_control::android::input::{self, Upright};
use iii_device_control::{Act, Pressed, Step, now_ms, run_steps};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout};
use tokio::sync::{Mutex, oneshot};

use crate::adb::{Adb, GONE, serial};
use crate::reading::{Activity, Running};

/// What our own answers begin with; `input` itself is told to be quiet.
const DONE: &str = "iii-done";
/// A busy emulator may not answer at once.
const LIFT_TRIES: u32 = 5;

pub struct Shell {
    adb: Adb,
    port: u16,
    /// How the screen lay when two fingers came down, while they are.
    two: Mutex<Option<Upright>>,
    stdin: Mutex<ChildStdin>,
    child: Mutex<Child>,
    pressed: StdMutex<Pressed>,
    pending: StdMutex<HashMap<u64, oneshot::Sender<bool>>>,
    next_id: AtomicU64,
    alive: AtomicBool,
    last_used: AtomicI64,
    activity: Arc<Activity>,
    /// While a finger is down, between two calls too.
    finger: StdMutex<Option<Running>>,
}

impl Shell {
    pub fn open(adb: &Adb, port: u16, activity: Arc<Activity>) -> Result<Arc<Self>, String> {
        // -T: no terminal, so nothing is echoed.
        let mut child = adb
            .command(&["-s", &serial(port), "shell", "-T"])
            .stdin(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("adb: {e}"))?;
        let stdin = child.stdin.take().ok_or("adb has no input")?;
        let stdout = child.stdout.take().ok_or("adb has no output")?;
        let shell = Arc::new(Self {
            adb: adb.clone(),
            port,
            two: Mutex::default(),
            stdin: Mutex::new(stdin),
            child: Mutex::new(child),
            pressed: StdMutex::default(),
            pending: StdMutex::default(),
            next_id: AtomicU64::new(1),
            alive: AtomicBool::new(true),
            last_used: AtomicI64::new(now_ms()),
            activity,
            finger: StdMutex::default(),
        });
        tokio::spawn(shell.clone().read(stdout));
        Ok(shell)
    }

    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }

    /// Nobody used it for so long, and nothing is held down in it.
    pub fn is_idle_for(&self, ms: i64) -> bool {
        now_ms() - self.last_used.load(Ordering::Relaxed) > ms && self.pressed().is_empty()
    }

    fn pressed(&self) -> std::sync::MutexGuard<'_, Pressed> {
        self.pressed.lock().unwrap_or_else(|p| p.into_inner())
    }

    // Change the activity guard in the same order as the presses. An old
    // release ignored by Pressed must leave the new finger's guard alone.
    fn note(&self, pressed: &mut Pressed, cmd: &Value, turn: u64) {
        pressed.note(cmd, turn);
        if cmd["op"] == "touch" {
            let mut finger = self.finger.lock().unwrap_or_else(|p| p.into_inner());
            match cmd["phase"].as_str() {
                Some("down") => *finger = Some(self.activity.begin()),
                Some("up") => *finger = None,
                _ => {}
            }
        }
    }

    async fn read(self: Arc<Self>, stdout: ChildStdout) {
        let mut lines = BufReader::new(stdout).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let Some((id, worked)) = answer(&line) else {
                continue;
            };
            let waiting = self.waiting().remove(&id);
            if let Some(waiting) = waiting {
                let _ = waiting.send(worked);
            }
        }
        self.alive.store(false, Ordering::SeqCst);
        // Whoever still waits hears that it is gone.
        self.waiting().clear();
    }

    fn waiting(&self) -> std::sync::MutexGuard<'_, HashMap<u64, oneshot::Sender<bool>>> {
        self.pending.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Send a command. The answer comes when it ran; `None` when there was
    /// nothing to run.
    async fn write(
        &self,
        cmd: &Value,
        turn: u64,
    ) -> Result<Option<oneshot::Receiver<bool>>, String> {
        let line = input::line(cmd)?;
        // In the order in which Android gets them: a finger of an earlier turn is
        // not lifted once somebody else's is down.
        let mut stdin = self.stdin.lock().await;
        {
            let mut pressed = self.pressed();
            if cmd["phase"] == "up" && pressed.is_later(cmd, turn) {
                return Ok(None);
            }
            self.note(&mut pressed, cmd, turn);
        }
        self.last_used.store(now_ms(), Ordering::Relaxed);
        let Some(line) = line else { return Ok(None) };
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.waiting().insert(id, tx);
        let line = format!("{line} </dev/null >/dev/null 2>&1; echo {DONE} {id} $?\n");
        let sent = stdin.write_all(line.as_bytes()).await;
        drop(stdin);
        if sent.is_err() || !self.is_alive() {
            self.waiting().remove(&id);
            return Err(GONE.into());
        }
        Ok(Some(rx))
    }

    /// Send, and wait until Android took it. `turn`: the one of the act it is a
    /// part of.
    pub async fn call(&self, cmd: Value, turn: u64) -> Result<(), String> {
        let _running = self.activity.begin();
        let touch = cmd["op"] == "touch";
        if !touch || (cmd.get("x2").is_none() && self.two.lock().await.is_none()) {
            return self.one(cmd, turn).await;
        }
        if cmd["phase"] == "down" {
            // One finger may be down already, and Android knows it by another way.
            let up = self.pressed().let_go(u64::MAX);
            for cmd in up.into_iter().filter(|cmd| cmd.get("x2").is_none()) {
                let _ = self.one(cmd, turn).await;
            }
        }
        self.two_fingers(&cmd, turn).await
    }

    /// Through the emulator's console: Android's own `input` moves one finger.
    async fn two_fingers(&self, cmd: &Value, turn: u64) -> Result<(), String> {
        input::check(cmd)?;
        let mut two = self.two.lock().await;
        if cmd["phase"] == "up" && self.pressed().is_later(cmd, turn) {
            return Ok(());
        }
        self.last_used.store(now_ms(), Ordering::Relaxed);
        if cmd["phase"] == "down" {
            let turned = self.adb.shell(self.port, Upright::ASK).await?;
            *two = Some(Upright::read(&turned)?);
        }
        // They never came down, or were lifted for somebody who took control: a
        // move would press them again.
        let Some(upright) = *two else { return Ok(()) };
        if cmd["phase"] != "up" {
            self.note(&mut self.pressed(), cmd, turn);
        }
        let events = input::fingers(cmd, &upright);
        let words = ["event", "send"].into_iter();
        let words: Vec<&str> = words.chain(events.iter().map(String::as_str)).collect();
        let sent = self.adb.console(self.port, &words).await;
        if cmd["phase"] == "up" {
            // Up only once the emulator said so.
            let mut held = cmd.clone();
            held["phase"] = json!(if sent.is_ok() { "up" } else { "down" });
            self.note(&mut self.pressed(), &held, turn);
            if sent.is_ok() {
                *two = None;
            }
        }
        sent.map_err(|refusal| refusal.to_string())
    }

    async fn one(&self, cmd: Value, turn: u64) -> Result<(), String> {
        let Some(answer) = self.write(&cmd, turn).await? else {
            return Ok(());
        };
        match tokio::time::timeout(Duration::from_secs(10), answer).await {
            Ok(Ok(true)) => Ok(()),
            Ok(Ok(false)) => Err("Android refused the input".into()),
            Ok(Err(_)) => Err(GONE.into()),
            Err(_) => Err("the emulator did not answer in 10s".into()),
        }
    }

    /// Run steps in order, each when the one before it ran. When it can't end,
    /// because somebody takes control or Android refuses a step, it lifts what
    /// it holds down.
    pub async fn play(self: &Arc<Self>, steps: Vec<Step>, act: &Act) -> Result<(), String> {
        let _running = self.activity.begin();
        let played = run_steps(steps, || act.check(), |cmd, _| self.call(cmd, act.turn())).await;
        if played.is_err() {
            self.let_go(act.turn()).await;
        }
        played
    }

    /// Lift every finger pressed until the end of turn `over`, and wait a moment
    /// until it is up. One that takes longer is lifted all the same. What went
    /// down since then is somebody else's.
    pub async fn let_go(self: &Arc<Self>, over: u64) {
        let up = self.pressed().let_go(over);
        let shell = self.clone();
        let lift = tokio::spawn(async move {
            for cmd in up {
                for _ in 0..LIFT_TRIES {
                    match shell.call(cmd.clone(), over).await {
                        Ok(()) => break,
                        Err(_) if !shell.is_alive() => return,
                        Err(error) => tracing::warn!(error, "a finger was not lifted"),
                    }
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
            }
        });
        let _ = tokio::time::timeout(Duration::from_secs(2), lift).await;
    }

    pub async fn close(&self) {
        self.alive.store(false, Ordering::SeqCst);
        let _ = self.child.lock().await.kill().await;
    }
}

/// `iii-done 7 0`: command 7 ran, and worked.
fn answer(line: &str) -> Option<(u64, bool)> {
    let mut words = line.trim().strip_prefix(DONE)?.split_whitespace();
    let id = words.next()?.parse().ok()?;
    Some((id, words.next()? == "0"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_our_own_answers_count() {
        assert_eq!(answer("iii-done 7 0"), Some((7, true)));
        assert_eq!(answer("iii-done 12 255\r"), Some((12, false)));
        for other in ["", "iii-done", "iii-done x 0", "WARNING: linker 7 0"] {
            assert_eq!(answer(other), None, "{other}");
        }
    }
}
