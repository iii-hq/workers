//! Touch, buttons and keys on their way to a leased device, over its
//! source's input line, positions as parts of the screen. Simlock and serve-sim take
//! a tag and JSON for each; what serve-emu takes is in [`crate::hub::emu`].
//!
//! The commands are those of `iii-device-control`, in the device's own pixels.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use iii_device_control::{Pressed, Step, run_steps};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::{Mutex as AsyncMutex, mpsc, watch};
use tokio_tungstenite::tungstenite::Message;

use crate::hub::emu;
use crate::source::{Failure, Input, Socket, Source, Speaks};

const TOUCH: u8 = 0x03;
const BUTTON: u8 = 0x04;
const KEY: u8 = 0x06;
const SCREEN: u8 = 0x82;
const ACCEPTED: u8 = 0x83;
/// The lease ended, and the pool says so by closing the line.
const LEASE_ENDED: u16 = 4001;

const READY_WITHIN: Duration = Duration::from_secs(15);
/// A finger that rests this long is one whose page is gone.
const RESTS_FOR: Duration = Duration::from_secs(10);
const GONE: &str = "the line to the device broke; try again";

/// What its source says of a device's screen.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Screen {
    pub width: f64,
    pub height: f64,
    /// It takes no touch and no keys, as an iPhone.
    #[serde(default)]
    pub input_unavailable: bool,
}

/// How the line is.
#[derive(Debug, Clone, PartialEq)]
enum State {
    Opening,
    Ready(Screen),
    /// Why it is over: `true` when the lease is too.
    Over(bool),
}

pub struct Line {
    out: mpsc::Sender<Message>,
    speaks: Speaks,
    state: watch::Receiver<State>,
    /// What is down, so that it can be lifted.
    pressed: Mutex<Pressed>,
    /// Which of Shift, Ctrl and Alt are down, for Android.
    held: Mutex<u32>,
    /// When something was last sent.
    sent: Mutex<Instant>,
    /// Two calls at once would mix their fingers and letters.
    playing: AsyncMutex<()>,
}

impl Line {
    /// Open the line and wait until the device takes input.
    pub async fn open(source: &Source, lease: &str) -> Result<Arc<Self>, Failure> {
        let broke = || Failure::Other(GONE.into());
        let Input {
            socket,
            speaks,
            screen,
        } = source.input(lease).await?;
        let (tell, mut state) = watch::channel(State::Opening);
        let (out, orders) = mpsc::channel(64);
        tokio::spawn(carry(socket, orders, tell, screen));
        let ready = state.wait_for(|s| *s != State::Opening);
        match tokio::time::timeout(READY_WITHIN, ready).await {
            Ok(Ok(now)) => match *now {
                State::Ready(screen) if screen.input_unavailable => {
                    return Err(Failure::Other(
                        "this device takes no touch and no keys from here".into(),
                    ));
                }
                State::Ready(_) => {}
                State::Over(true) => return Err(Failure::LeaseEnded),
                _ => return Err(broke()),
            },
            _ => return Err(broke()),
        }
        Ok(Arc::new(Self {
            out,
            speaks,
            state,
            pressed: Mutex::default(),
            held: Mutex::default(),
            sent: Mutex::new(Instant::now()),
            playing: AsyncMutex::default(),
        }))
    }

    /// Whether it can still be used; else a new one has to be opened.
    pub fn is_open(&self) -> bool {
        matches!(*self.state.borrow(), State::Ready(_))
    }

    /// Whether the pool closed it because the lease ended.
    pub fn lease_ended(&self) -> bool {
        *self.state.borrow() == State::Over(true)
    }

    /// The screen's size now.
    pub fn screen(&self) -> Option<Screen> {
        match *self.state.borrow() {
            State::Ready(screen) => Some(screen),
            _ => None,
        }
    }

    /// One command, as a finger on the page sends them.
    pub async fn send(&self, cmd: Value) -> Result<(), String> {
        let State::Ready(screen) = *self.state.borrow() else {
            return Err(GONE.into());
        };
        let message = match self.speaks {
            Speaks::ServeSim => Some(message(&cmd, screen)?),
            Speaks::ServeEmu => {
                let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
                emu::message(&cmd, screen, &mut held)?.map(|m| Message::text(m.to_string()))
            }
        };
        self.pressed().note(&cmd);
        let Some(message) = message else {
            return Ok(());
        };
        *self.sent() = Instant::now();
        self.out.send(message).await.map_err(|_| GONE.to_string())
    }

    /// Whether it takes a text as such, and not key by key.
    pub fn takes_text(&self) -> bool {
        self.speaks == Speaks::ServeEmu
    }

    fn pressed(&self) -> std::sync::MutexGuard<'_, Pressed> {
        self.pressed.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn sent(&self) -> std::sync::MutexGuard<'_, Instant> {
        self.sent.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A finger of the live view. When nothing more is heard of one that is
    /// down, it is lifted.
    pub async fn finger(self: &Arc<Self>, cmd: Value) -> Result<(), String> {
        let lands = cmd["phase"] == "down";
        self.send(cmd).await?;
        if lands {
            let line = self.clone();
            tokio::spawn(async move {
                while !line.pressed().is_empty() {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    let rests = line.sent().elapsed() >= RESTS_FOR;
                    if rests {
                        line.let_go().await;
                        return;
                    }
                }
            });
        }
        Ok(())
    }

    /// Commands in order, with their pauses. Whatever stops them, nothing stays
    /// pressed.
    pub async fn play(&self, steps: Vec<Step>) -> Result<(), String> {
        let _alone = self.playing.lock().await;
        let check = || {
            if self.is_open() {
                Ok(())
            } else {
                Err(GONE.into())
            }
        };
        let played = run_steps(steps, check, |cmd, _| self.send(cmd)).await;
        if played.is_err() {
            self.let_go().await;
        }
        played
    }

    /// Lift everything that is down.
    pub async fn let_go(&self) {
        let lifts = self.pressed().let_go();
        for cmd in lifts {
            let _ = self.send(cmd).await;
        }
    }
}

/// Carry orders to the device, and what comes back, until either ends. A line
/// that doesn't tell the screen's size itself comes with it, and is ready at
/// once.
async fn carry(
    socket: Socket,
    mut orders: mpsc::Receiver<Message>,
    tell: watch::Sender<State>,
    mut size: Option<watch::Receiver<Screen>>,
) {
    let (mut to, mut from) = socket.split();
    if let Some(size) = &mut size {
        tell.send_replace(State::Ready(*size.borrow_and_update()));
    }
    let mut accepted = false;
    let mut lease_ended = false;
    loop {
        tokio::select! {
            order = orders.recv() => {
                let Some(order) = order else { break };
                if to.send(order).await.is_err() {
                    break;
                }
            }
            screen = changed(&mut size) => {
                tell.send_replace(State::Ready(screen));
            }
            heard = from.next() => match heard {
                Some(Ok(Message::Binary(bytes))) => match bytes.split_first() {
                    Some((&ACCEPTED, _)) => accepted = true,
                    Some((&SCREEN, json)) if accepted => {
                        if let Ok(screen) = serde_json::from_slice::<Screen>(json)
                            && screen.width > 0.0
                            && screen.height > 0.0
                        {
                            tell.send_replace(State::Ready(screen));
                        }
                    }
                    _ => {}
                },
                Some(Ok(Message::Close(close))) => {
                    lease_ended = close.is_some_and(|c| {
                        u16::from(c.code) == LEASE_ENDED && c.reason.as_str() != "identity expired"
                    });
                    break;
                }
                Some(Ok(_)) => {}
                Some(Err(_)) | None => break,
            }
        }
    }
    tell.send_replace(State::Over(lease_ended));
    let _ = to.close().await;
}

/// The next size, if it is told beside the line.
async fn changed(size: &mut Option<watch::Receiver<Screen>>) -> Screen {
    if let Some(size) = size
        && size.changed().await.is_ok()
    {
        return *size.borrow_and_update();
    }
    std::future::pending().await
}

/// Where a finger is, as a part of the screen. One that leaves it stays at its
/// edge.
pub(crate) fn position(cmd: &Value, screen: Screen) -> Result<(f64, f64), String> {
    if cmd.get("x2").is_some() {
        return Err("these devices take one finger only".into());
    }
    let part = |axis: &str, whole: f64| (cmd[axis].as_f64().unwrap_or(0.0) / whole).clamp(0.0, 1.0);
    Ok((part("x", screen.width), part("y", screen.height)))
}

/// A command as Simlock and serve-sim read it.
fn message(cmd: &Value, screen: Screen) -> Result<Message, String> {
    let phase = cmd["phase"].as_str().unwrap_or_default();
    let (tag, body) = match cmd["op"].as_str() {
        Some("touch") => {
            let (x, y) = position(cmd, screen)?;
            let kind = match phase {
                "down" => "begin",
                "move" => "move",
                "up" => "end",
                _ => return Err("phase must be down, move or up".into()),
            };
            (TOUCH, json!({ "type": kind, "x": x, "y": y }))
        }
        Some("button") => {
            let button = match cmd["button"].as_str().unwrap_or_default() {
                name @ ("home" | "back" | "lock") => name,
                "recents" => "app_switcher",
                _ => return Err("unknown button: home, back, recents or lock".into()),
            };
            (BUTTON, json!({ "button": button }))
        }
        Some("key") => {
            if !matches!(phase, "down" | "up") {
                return Err("phase must be down or up".into());
            }
            (KEY, json!({ "type": phase, "usage": cmd["usage"] }))
        }
        _ => return Err("unknown command".into()),
    };
    let mut bytes = vec![tag];
    bytes.extend(body.to_string().into_bytes());
    Ok(Message::binary(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Screen = Screen {
        width: 1_000.0,
        height: 2_000.0,
        input_unavailable: false,
    };

    fn sent(cmd: Value) -> (u8, Value) {
        let bytes = message(&cmd, SCREEN).unwrap().into_data();
        (bytes[0], serde_json::from_slice(&bytes[1..]).unwrap())
    }

    #[test]
    fn commands_are_written_as_the_pool_reads_them() {
        assert_eq!(
            sent(json!({ "op": "touch", "phase": "down", "x": 500, "y": 500 })),
            (0x03, json!({ "type": "begin", "x": 0.5, "y": 0.25 }))
        );
        // A finger that leaves the screen stays at its edge.
        assert_eq!(
            sent(json!({ "op": "touch", "phase": "up", "x": -20, "y": 2_400 })),
            (0x03, json!({ "type": "end", "x": 0.0, "y": 1.0 }))
        );
        assert_eq!(
            sent(json!({ "op": "button", "button": "recents" })),
            (0x04, json!({ "button": "app_switcher" }))
        );
        assert_eq!(
            sent(json!({ "op": "key", "phase": "down", "usage": 4 })),
            (0x06, json!({ "type": "down", "usage": 4 }))
        );
    }

    #[test]
    fn what_a_pool_has_no_way_for_is_refused() {
        for cmd in [
            json!({ "op": "touch", "phase": "down", "x": 1, "y": 1, "x2": 2, "y2": 2 }),
            json!({ "op": "touch", "phase": "press", "x": 1, "y": 1 }),
            json!({ "op": "button", "button": "volume_up" }),
            json!({ "op": "key", "phase": "press", "usage": 4 }),
            json!({ "op": "dance" }),
        ] {
            assert!(message(&cmd, SCREEN).is_err(), "{cmd}");
        }
    }
}
