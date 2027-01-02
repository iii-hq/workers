//! A video touch names the picture on which it was made. Keep a drag on
//! the same input path if the next video starts while it is under way.

use std::time::Duration;

use iii_device_control::Act;
use iii_device_control::android::input::{self, Upright};
use iii_device_control::android::scrcpy::{Act as Action, Phase, Place};
use serde_json::json;

use super::{AGAIN, ENDED, Fingers, Registry, Session, timeout};
use crate::emulators::Emulators;
use crate::functions::{PictureSize, TouchInput};

const WRITE: Duration = Duration::from_secs(1);
const OUTSIDE: &str = "the touch is outside the picture";

impl PictureSize {
    fn place(self, (x, y): (f64, f64)) -> Result<Place, String> {
        if !(0.0..f64::from(self.width)).contains(&x) || !(0.0..f64::from(self.height)).contains(&y)
        {
            return Err(OUTSIDE.into());
        }
        Place::new(x as u16, y as u16, (self.width, self.height)).ok_or_else(|| OUTSIDE.into())
    }

    fn scale(self, screen: Upright) -> Result<(f64, f64), String> {
        let (w, h) = if screen.turns % 2 == 1 {
            (screen.height, screen.width)
        } else {
            (screen.width, screen.height)
        };
        if self.width.cmp(&self.height) != w.total_cmp(&h) {
            return Err("the screen has turned since this picture was taken".into());
        }
        Ok((w / f64::from(self.width), h / f64::from(self.height)))
    }
}

impl Registry {
    pub(super) fn finish_shell_touch(&mut self, udid: &str, over: u64) -> bool {
        if self.in_shell.get(udid).is_some_and(|turn| *turn <= over) {
            self.in_shell.remove(udid);
            return true;
        }
        false
    }
}

impl Emulators {
    pub(crate) async fn touch(&self, req: &TouchInput, act: &Act) -> Result<(), String> {
        let phase = match req.phase.as_str() {
            "down" => Phase::Down,
            "move" => Phase::Move,
            "up" => Phase::Up,
            _ => return Err("phase must be down, move or up".into()),
        };
        let second = req.x2.zip(req.y2);
        let mut cmd = json!({ "op": "touch", "phase": req.phase, "x": req.x, "y": req.y });
        if let Some((x2, y2)) = second {
            cmd["x2"] = json!(x2);
            cmd["y2"] = json!(y2);
        }
        if let Some(size) = req.picture {
            if act.chat().is_some() {
                return Err("a video touch is for a person at a console".into());
            }
            let turn = act
                .held_turn()
                .ok_or("take control before touching the video")?;
            if self.videos.lock().ready.get(&req.udid) != Some(&turn) {
                return Err("take control before touching the video".into());
            }
            if req.x2.is_some() != req.y2.is_some() {
                return Err("the second finger needs both x2 and y2".into());
            }
            // Check both before either moves.
            let first = size.place((req.x, req.y))?;
            let other = second.map(|point| size.place(point)).transpose()?;
            let session = {
                let registry = self.videos.lock();
                registry
                    .sessions
                    .get(&req.udid)
                    .filter(|s| s.turn >= turn)
                    .filter(|_| phase == Phase::Down || !registry.in_shell.contains_key(&req.udid))
                    .cloned()
            };
            if let Some(session) = session {
                let mut hand = session.hand.lock().await;
                if let Some(fingers) = hand.as_mut().filter(|_| session.end.borrow().is_none()) {
                    for (id, at) in [Some(first), other].into_iter().flatten().enumerate() {
                        let action = Action::Finger {
                            id: id as u8,
                            phase,
                            at,
                        };
                        session.send(fingers, act, action).await?;
                    }
                    return Ok(());
                }
            }
            // Taking control can end the stream just before the touch arrives.
            let (adb, port) = self.reach(&req.udid)?;
            act.check()?;
            let guard = super::Guard { adb, port };
            guard.open().await?;
            let screen =
                Upright::read(&super::guard::query(&guard.adb, port, Upright::ASK).await?)?;
            let (sx, sy) = match size.scale(screen) {
                Ok(scale) => scale,
                Err(why) => {
                    act.check()?;
                    let lift = self.videos.lock().finish_shell_touch(&req.udid, act.turn());
                    if lift {
                        self.shell(&req.udid).await?.let_go(act.turn()).await;
                    }
                    return Err(why);
                }
            };
            cmd["x"] = json!((req.x * sx).floor());
            cmd["y"] = json!((req.y * sy).floor());
            if let Some((x, y)) = second {
                cmd["x2"] = json!((x * sx).floor());
                cmd["y2"] = json!((y * sy).floor());
            }
        }
        input::check(&cmd)?;
        let shell = self.shell(&req.udid).await?;
        act.check()?;
        if req.picture.is_some() {
            let mut registry = self.videos.lock();
            let turn = act.held_turn().ok_or(AGAIN)?;
            if registry.ready.get(&req.udid) != Some(&turn) {
                return Err(AGAIN.into());
            }
            if phase == Phase::Down {
                registry.in_shell.insert(req.udid.clone(), act.turn());
            }
        }
        shell.call(cmd, act.turn()).await?;
        if phase == Phase::Up {
            self.videos.lock().finish_shell_touch(&req.udid, act.turn());
        }
        Ok(())
    }
}

impl Session {
    pub(super) async fn send(
        &self,
        fingers: &mut Fingers,
        act: &Act,
        action: Action,
    ) -> Result<(), String> {
        // No chat gets to scrcpy, not even to turn the screen.
        if act.chat().is_some() {
            return Err("only a person at a console acts on the video".into());
        }
        // Asking the device takes too long for every move of a finger. A move goes by
        // the check that every picture goes by, a touch that begins has its own.
        let goes_on = matches!(
            action,
            Action::Finger {
                phase: Phase::Move | Phase::Up,
                ..
            }
        );
        if goes_on && self.pictures.fresh() {
            // Android's own events end the video sooner than that check.
        } else if let Err(why) = self.guard.open().await {
            self.finish(why.clone());
            return Err(why);
        }
        if let Some(why) = self.end.borrow().clone() {
            return Err(why);
        }
        let _running = fingers.activity.begin();
        act.check()?;
        // Every hand belongs to one session. It is closed before the next
        // holder can press, so cleanup can lift only that session's fingers.
        if matches!(action, Action::Finger { .. })
            && act.held_turn().is_none_or(|turn| turn > self.turn)
        {
            return Err(AGAIN.into());
        }
        if let Action::Finger {
            phase: Phase::Down,
            id,
            ..
        } = action
        {
            fingers.down[id as usize].get_or_insert_with(|| fingers.activity.begin());
        }
        match timeout(WRITE, fingers.hand.act(action)).await {
            Ok(Ok(true)) => {
                if let Action::Finger {
                    phase: Phase::Up,
                    id,
                    ..
                } = action
                {
                    fingers.down[id as usize] = None;
                }
            }
            Ok(Ok(false)) => return Err("the finger was already down or has been lifted".into()),
            _ => {
                self.finish(ENDED.into());
                return Err(ENDED.into());
            }
        }
        Ok(())
    }
}

impl Fingers {
    pub(super) async fn lift(&mut self) -> Result<(), String> {
        let _running = self.activity.begin();
        timeout(WRITE, self.hand.lift(self.size))
            .await
            .map_err(|_| ENDED)?
            .map_err(|_| ENDED)?;
        self.down = [None, None];
        Ok(())
    }
}
