//! Touch, buttons and keys on their way to a leased device, over its
//! source's input line, positions as parts of the screen. Simlock and serve-sim take
//! a tag and JSON for each; what serve-emu takes is in [`crate::hub::emu`].
//!
//! The commands are those of `iii-device-control`, in the device's own pixels.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use iii_device_control::{Pressed, Step, run_steps};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard, mpsc, watch};
use tokio::time::Instant;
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
/// The live view's finger waits this long for a gesture to end.
const WAITS_FOR: Duration = Duration::from_secs(2);
const BUSY: &str = "something else is touching this device just now; try again in a moment";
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

/// The live view's finger while it is down.
struct Finger {
    /// None before or after it has the same.
    number: u64,
    /// Its last command: it is lifted where it is.
    last: Value,
    heard: Instant,
    /// Until it is lifted, no gesture touches the screen.
    touch: OwnedMutexGuard<()>,
}

pub struct Line {
    out: mpsc::Sender<Message>,
    speaks: Speaks,
    state: watch::Receiver<State>,
    /// What is down but the live view's finger, so that it can be lifted.
    pressed: Mutex<Pressed>,
    /// Which of Shift, Ctrl and Alt are down, for Android.
    held: Mutex<u32>,
    /// Two calls at once would mix their fingers and letters.
    playing: AsyncMutex<()>,
    /// Whose the touch is, a gesture's or the live view's: there is one.
    touching: Arc<AsyncMutex<()>>,
    finger: Mutex<Option<Finger>>,
    /// How many fingers the live view has put down.
    fingers: AtomicU64,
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
        Ok(Arc::new(Self::over(out, speaks, state)))
    }

    fn over(out: mpsc::Sender<Message>, speaks: Speaks, state: watch::Receiver<State>) -> Self {
        Self {
            out,
            speaks,
            state,
            pressed: Mutex::default(),
            held: Mutex::default(),
            playing: AsyncMutex::default(),
            touching: Arc::default(),
            finger: Mutex::default(),
            fingers: AtomicU64::default(),
        }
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

    /// One command.
    pub async fn send(&self, cmd: Value) -> Result<(), String> {
        let message = self.written(&cmd)?;
        self.pressed().note(&cmd, 0);
        self.pass_on(message).await
    }

    /// A command as the other side reads it; `None` for one it needs nothing for.
    fn written(&self, cmd: &Value) -> Result<Option<Message>, String> {
        let State::Ready(screen) = *self.state.borrow() else {
            return Err(GONE.into());
        };
        match self.speaks {
            Speaks::ServeSim => message(cmd, screen).map(Some),
            Speaks::ServeEmu => {
                let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
                let message = emu::message(cmd, screen, &mut held)?;
                Ok(message.map(|m| Message::text(m.to_string())))
            }
        }
    }

    async fn pass_on(&self, message: Option<Message>) -> Result<(), String> {
        let Some(message) = message else {
            return Ok(());
        };
        self.out.send(message).await.map_err(|_| GONE.to_string())
    }

    /// Whether it takes a text as such, and not key by key.
    pub fn takes_text(&self) -> bool {
        self.speaks == Speaks::ServeEmu
    }

    fn pressed(&self) -> MutexGuard<'_, Pressed> {
        self.pressed.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn down(&self) -> MutexGuard<'_, Option<Finger>> {
        self.finger.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The live view's finger. It and a gesture take turns. When nothing more is
    /// heard of one that is down, it is lifted.
    pub async fn finger(self: &Arc<Self>, cmd: Value) -> Result<(), String> {
        let message = self.written(&cmd)?;
        match cmd["phase"].as_str() {
            Some("down") => self.land(cmd, message).await,
            Some("up") => {
                let finger = self.down().take();
                // It was lifted already, and the touch is somebody else's now.
                let Some(finger) = finger else {
                    return Ok(());
                };
                let lifted = self.pass_on(message).await;
                drop(finger);
                lifted
            }
            _ => {
                match self.down().as_mut() {
                    Some(finger) => (finger.last, finger.heard) = (cmd, Instant::now()),
                    None => return Ok(()),
                }
                self.pass_on(message).await
            }
        }
    }

    async fn land(self: &Arc<Self>, cmd: Value, message: Option<Message>) -> Result<(), String> {
        let before = self.down().take();
        let touch = match before {
            // It never came up, or another page touches, too.
            Some(before) => self.lift(before).await,
            None => {
                let free = self.touching.clone().lock_owned();
                let free = tokio::time::timeout(WAITS_FOR, free).await;
                free.map_err(|_| BUSY.to_string())?
            }
        };
        let number = self.fingers.fetch_add(1, Ordering::Relaxed);
        *self.down() = Some(Finger {
            number,
            last: cmd,
            heard: Instant::now(),
            touch,
        });
        let landed = self.pass_on(message).await;
        if landed.is_err() {
            self.take_finger(number);
            return landed;
        }
        let line = self.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(1)).await;
                let heard = line.heard_of(number);
                if heard.is_none_or(|at| at.elapsed() >= RESTS_FOR) {
                    break;
                }
            }
            // Only this one: whatever is down since is somebody else's.
            let finger = line.take_finger(number);
            if let Some(finger) = finger {
                drop(line.lift(finger).await);
            }
        });
        Ok(())
    }

    fn take_finger(&self, number: u64) -> Option<Finger> {
        self.down().take_if(|finger| finger.number == number)
    }

    /// When something was last heard of this finger, while it is down.
    fn heard_of(&self, number: u64) -> Option<Instant> {
        let down = self.down();
        let finger = down.as_ref().filter(|finger| finger.number == number);
        finger.map(|finger| finger.heard)
    }

    /// Lift it where it is. The touch is the next one's then.
    async fn lift(&self, finger: Finger) -> OwnedMutexGuard<()> {
        let Finger {
            last: mut cmd,
            touch,
            ..
        } = finger;
        cmd["phase"] = json!("up");
        if let Ok(message) = self.written(&cmd) {
            let _ = self.pass_on(message).await;
        }
        touch
    }

    /// Commands in order, with their pauses. Whatever stops them, nothing stays
    /// pressed.
    pub async fn play(&self, steps: Vec<Step>) -> Result<(), String> {
        // In this order: while a gesture waits for a finger to be lifted, keys and
        // buttons go on.
        let _touch = match steps.iter().any(|(cmd, _)| cmd["op"] == "touch") {
            true => Some(self.touching.lock().await),
            false => None,
        };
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

    /// Lift everything that [`Self::play`] has down.
    async fn let_go(&self) {
        let lifts = self.pressed().let_go(u64::MAX);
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

    /// A line with nobody at its other end, and what arrives there.
    fn line() -> (Arc<Line>, mpsc::Receiver<Message>, watch::Sender<State>) {
        let (tell, state) = watch::channel(State::Ready(SCREEN));
        let (out, orders) = mpsc::channel(64);
        (
            Arc::new(Line::over(out, Speaks::ServeSim, state)),
            orders,
            tell,
        )
    }

    fn touch(phase: &str) -> Value {
        json!({ "op": "touch", "phase": phase, "x": 500, "y": 500 })
    }

    fn press(ms: u64) -> Vec<Step> {
        vec![(touch("down"), ms), (touch("up"), 0)]
    }

    /// The phase of each touch that arrived, and `key` or `button`.
    fn arrived(orders: &mut mpsc::Receiver<Message>) -> Vec<String> {
        let mut all = Vec::new();
        while let Ok(order) = orders.try_recv() {
            let bytes = order.into_data();
            let body: Value = serde_json::from_slice(&bytes[1..]).unwrap();
            all.push(match bytes[0] {
                TOUCH => body["type"].as_str().unwrap().to_string(),
                BUTTON => "button".into(),
                _ => "key".into(),
            });
        }
        all
    }

    #[tokio::test(start_paused = true)]
    async fn a_finger_and_a_gesture_take_turns() {
        let (line, mut orders, _state) = line();
        line.finger(touch("down")).await.unwrap();
        let other = line.clone();
        let gesture = tokio::spawn(async move { other.play(press(500)).await });
        tokio::time::sleep(Duration::from_secs(1)).await;
        line.finger(touch("move")).await.unwrap();
        // A key needs no finger, and doesn't wait for one.
        let button = json!({ "op": "button", "button": "home" });
        line.play(vec![(button, 0)]).await.unwrap();
        assert_eq!(arrived(&mut orders), ["begin", "move", "button"]);
        line.finger(touch("up")).await.unwrap();
        gesture.await.unwrap().unwrap();
        assert_eq!(arrived(&mut orders), ["end", "begin", "end"]);

        // The other way round.
        let other = line.clone();
        let gesture = tokio::spawn(async move { other.play(press(1_000)).await });
        tokio::time::sleep(Duration::from_millis(100)).await;
        line.finger(touch("down")).await.unwrap();
        gesture.await.unwrap().unwrap();
        line.finger(touch("up")).await.unwrap();
        assert_eq!(arrived(&mut orders), ["begin", "end", "begin", "end"]);

        // One that waited too long isn't down, and its moves are nobody's.
        let other = line.clone();
        let gesture = tokio::spawn(async move { other.play(press(9_000)).await });
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(line.finger(touch("down")).await, Err(BUSY.to_string()));
        for phase in ["move", "up"] {
            line.finger(touch(phase)).await.unwrap();
        }
        gesture.await.unwrap().unwrap();
        assert_eq!(arrived(&mut orders), ["begin", "end"]);
        assert!(line.finger(touch("press")).await.is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn a_finger_that_rests_is_lifted_and_nobody_elses_touch() {
        let (line, mut orders, _state) = line();
        line.finger(touch("down")).await.unwrap();
        line.finger(touch("up")).await.unwrap();
        // Longer than a finger may rest.
        line.play(press(20_000)).await.unwrap();
        assert_eq!(arrived(&mut orders), ["begin", "end", "begin", "end"]);

        line.finger(touch("down")).await.unwrap();
        tokio::time::sleep(Duration::from_secs(8)).await;
        line.finger(touch("move")).await.unwrap();
        tokio::time::sleep(Duration::from_secs(8)).await;
        assert_eq!(arrived(&mut orders), ["begin", "move"], "it still moves");
        tokio::time::sleep(Duration::from_secs(4)).await;
        assert_eq!(arrived(&mut orders), ["end"]);
        line.play(press(60)).await.unwrap();
        assert_eq!(arrived(&mut orders), ["begin", "end"]);

        // One that comes down twice was lifted in between.
        line.finger(touch("down")).await.unwrap();
        line.finger(touch("down")).await.unwrap();
        line.finger(touch("up")).await.unwrap();
        assert_eq!(arrived(&mut orders), ["begin", "end", "begin", "end"]);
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
