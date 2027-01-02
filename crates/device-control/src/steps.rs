//! Input as steps: a command for the device, then a pause. A gesture is composed
//! here, and stops between two steps when it may not go on.

use std::time::Duration;

use serde_json::{Value, json};

/// A long pause looks this often whether it may go on.
const LOOK_MS: u64 = 100;

/// Send `steps` in order, pausing after each, for as long as `check` lets it.
pub async fn run_steps<F>(
    steps: Vec<Step>,
    check: impl Fn() -> Result<(), String>,
    send: impl Fn(Value, bool) -> F,
) -> Result<(), String>
where
    F: Future<Output = Result<(), String>>,
{
    let last = steps.len().saturating_sub(1);
    for (i, (cmd, mut left)) in steps.into_iter().enumerate() {
        check()?;
        send(cmd, i == last).await?;
        while left > 0 {
            let nap = left.min(LOOK_MS);
            tokio::time::sleep(Duration::from_millis(nap)).await;
            left -= nap;
            check()?;
        }
    }
    Ok(())
}

/// What is down on one device: a touch, buttons, keys, each with the turn of the
/// act that pressed it ([`crate::Act::turn`]). Whoever is cut off in the middle
/// can't lift them any more, so somebody else has to.
#[derive(Default)]
pub struct Pressed(Vec<(String, Value, u64)>);

impl Pressed {
    /// Follow a command of an act of `turn` on its way to the device.
    pub fn note(&mut self, cmd: &Value, turn: u64) {
        let Some(what) = Self::what(cmd) else { return };
        let known = self.0.iter().position(|(w, ..)| *w == what);
        match (cmd["phase"].as_str(), known) {
            (Some("up"), Some(i)) => {
                self.0.remove(i);
            }
            // A finger is lifted where it is, not where it came down.
            (Some("move"), Some(i)) => self.0[i].1 = cmd.clone(),
            // Pressed again, it is whoever's who pressed it last.
            (Some("down"), Some(i)) => self.0[i] = (what, cmd.clone(), turn),
            (Some("down"), None) => self.0.push((what, cmd.clone(), turn)),
            _ => {}
        }
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The commands that lift everything pressed until the end of turn `over`, the
    /// last pressed first.
    pub fn let_go(&mut self, over: u64) -> Vec<Value> {
        let lift = |(_, mut cmd, _): (String, Value, u64)| {
            cmd["phase"] = json!("up");
            cmd
        };
        let old = self.0.extract_if(.., |(_, _, turn)| *turn <= over);
        let mut up: Vec<Value> = old.map(lift).collect();
        up.reverse();
        up
    }

    /// What `cmd` is about was pressed after turn `over`.
    pub fn is_later(&self, cmd: &Value, over: u64) -> bool {
        let what = Self::what(cmd);
        (self.0.iter()).any(|(w, _, turn)| Some(w) == what.as_ref() && *turn > over)
    }

    fn what(cmd: &Value) -> Option<String> {
        match cmd["op"].as_str()? {
            "touch" => Some("touch".into()),
            "button" => Some(format!("button {}", cmd["button"])),
            "key" => Some(format!("key {}", cmd["usage"])),
            _ => None,
        }
    }
}

/// One step of a composed gesture: a command, then a pause in ms.
pub type Step = (Value, u64);

fn touch(phase: &str, x: f64, y: f64, second: Option<(f64, f64)>) -> Value {
    let mut v = json!({ "op": "touch", "phase": phase, "x": x, "y": y });
    if let Some((x2, y2)) = second {
        v["x2"] = json!(x2);
        v["y2"] = json!(y2);
    }
    v
}

/// Down, a move every `pace_ms`, up: finger positions as a function of progress
/// `t` in 0..=1, with an optional second finger (pinch).
fn drag(
    duration_ms: u64,
    pace_ms: u64,
    first: impl Fn(f64) -> (f64, f64),
    second: impl Fn(f64) -> Option<(f64, f64)>,
) -> Vec<Step> {
    let steps = (duration_ms / pace_ms).clamp(2, 600);
    let (x0, y0) = first(0.0);
    let mut out = vec![(touch("down", x0, y0, second(0.0)), pace_ms)];
    for i in 1..=steps {
        let t = i as f64 / steps as f64;
        let (x, y) = first(t);
        out.push((touch("move", x, y, second(t)), pace_ms));
    }
    let (x1, y1) = first(1.0);
    out.push((touch("up", x1, y1, second(1.0)), 0));
    out
}

fn tap(x: f64, y: f64, hold_ms: u64) -> Vec<Step> {
    vec![
        (touch("down", x, y, None), hold_ms.max(40)),
        (touch("up", x, y, None), 0),
    ]
}

fn swipe(from: (f64, f64), to: (f64, f64), duration_ms: u64, pace_ms: u64) -> Vec<Step> {
    drag(
        duration_ms,
        pace_ms,
        |t| (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t),
        |_| None,
    )
}

/// Two fingers on a diagonal through `center`, `from`→`to` pixels apart:
/// `to > from` zooms in, `to < from` zooms out.
fn pinch(center: (f64, f64), from: f64, to: f64, duration_ms: u64, pace_ms: u64) -> Vec<Step> {
    let half = move |t: f64| (from + (to - from) * t) / 2.0 / std::f64::consts::SQRT_2;
    drag(
        duration_ms,
        pace_ms,
        move |t| (center.0 - half(t), center.1 - half(t)),
        move |t| Some((center.0 + half(t), center.1 + half(t))),
    )
}

/// A gesture as callers name it, in screen pixels.
#[derive(Debug, Clone, Default)]
pub struct Gesture<'a> {
    /// `tap`, `double_tap`, `long_press`, `swipe` or `pinch`.
    pub kind: &'a str,
    /// Where it starts (pinch: its center).
    pub at: (f64, f64),
    /// Swipe: where it ends.
    pub to: Option<(f64, f64)>,
    /// Pinch: how far apart the fingers are at the start and the end.
    pub distances: Option<(f64, f64)>,
    pub duration_ms: Option<u64>,
}

impl Gesture<'_> {
    /// Its steps, with a move every `pace_ms`: what the device can follow.
    pub fn steps(&self, pace_ms: u64) -> Result<Vec<Step>, String> {
        let (x, y) = self.at;
        Ok(match self.kind {
            "tap" => tap(x, y, 60),
            "double_tap" => {
                let mut steps = tap(x, y, 50);
                steps.last_mut().expect("tap has steps").1 = 80;
                steps.extend(tap(x, y, 50));
                steps
            }
            "long_press" => tap(x, y, self.duration_ms.unwrap_or(800)),
            "swipe" => {
                let to = self.to.ok_or("swipe needs to_x and to_y")?;
                swipe(self.at, to, self.duration_ms.unwrap_or(300), pace_ms)
            }
            "pinch" => {
                let (from, to) = self
                    .distances
                    .ok_or("pinch needs from_distance and to_distance")?;
                pinch(self.at, from, to, self.duration_ms.unwrap_or(400), pace_ms)
            }
            other => return Err(format!("unknown gesture '{other}'")),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    fn key(usage: u32, phase: &str) -> Value {
        json!({ "op": "key", "usage": usage, "phase": phase })
    }

    #[test]
    fn what_is_down_is_lifted_where_it_is() {
        let mut pressed = Pressed::default();
        for cmd in [
            key(225, "down"),
            key(4, "down"),
            key(4, "up"),
            touch("down", 1.0, 1.0, None),
            touch("move", 5.0, 9.0, None),
        ] {
            pressed.note(&cmd, 1);
        }
        assert_eq!(
            pressed.let_go(1),
            [touch("up", 5.0, 9.0, None), key(225, "up")]
        );
        assert!(pressed.let_go(1).is_empty());
        // The rest of a drag that was cut off presses nothing.
        pressed.note(&touch("move", 6.0, 9.0, None), 1);
        assert!(pressed.let_go(1).is_empty());
    }

    #[test]
    fn what_a_later_turn_pressed_stays_down() {
        let mut pressed = Pressed::default();
        pressed.note(&key(225, "down"), 1);
        pressed.note(&touch("down", 1.0, 1.0, None), 1);
        // The next one's finger comes down where the last one's still is.
        pressed.note(&touch("down", 2.0, 2.0, None), 2);
        assert!(pressed.is_later(&touch("up", 1.0, 1.0, None), 1));
        assert!(!pressed.is_later(&key(225, "up"), 1));
        assert_eq!(pressed.let_go(1), [key(225, "up")]);
        assert_eq!(pressed.let_go(2), [touch("up", 2.0, 2.0, None)]);
    }

    #[test]
    fn swipe_starts_and_ends_on_the_endpoints() {
        let steps = swipe((100.0, 800.0), (100.0, 200.0), 300, 17);
        assert_eq!(steps.first().unwrap().0["phase"], "down");
        assert_eq!(steps.first().unwrap().0["y"], 800.0);
        let last = &steps.last().unwrap().0;
        assert_eq!(
            (last["phase"].as_str(), last["y"].as_f64()),
            (Some("up"), Some(200.0))
        );
    }

    #[test]
    fn pinch_moves_two_fingers_apart_around_the_center() {
        let steps = pinch((500.0, 1000.0), 100.0, 400.0, 200, 17);
        let spread = |v: &Value| v["x2"].as_f64().unwrap() - v["x"].as_f64().unwrap();
        let first = &steps.first().unwrap().0;
        let last = &steps.last().unwrap().0;
        assert!(spread(last) > spread(first) * 3.9);
        let mid = (first["x"].as_f64().unwrap() + first["x2"].as_f64().unwrap()) / 2.0;
        assert!((mid - 500.0).abs() < 1e-9);
    }

    #[test]
    fn a_gesture_says_what_it_lacks() {
        let gesture = |kind| Gesture {
            kind,
            ..Gesture::default()
        };
        assert_eq!(gesture("double_tap").steps(17).unwrap().len(), 4);
        assert!(gesture("swipe").steps(17).unwrap_err().contains("to_x"));
        assert!(gesture("pinch").steps(17).unwrap_err().contains("distance"));
        assert!(gesture("wave").steps(17).unwrap_err().contains("wave"));
    }

    /// How many steps go out when control changes hands after `looks` looks.
    async fn sent(steps: Vec<Step>, looks: usize) -> (usize, bool) {
        let (out, looked) = (RefCell::new(0), Cell::new(0));
        let ended = run_steps(
            steps,
            || {
                looked.set(looked.get() + 1);
                if looked.get() > looks {
                    return Err("stopped".into());
                }
                Ok(())
            },
            |_, _| {
                *out.borrow_mut() += 1;
                async { Ok(()) }
            },
        )
        .await;
        (out.into_inner(), ended.is_ok())
    }

    #[tokio::test(start_paused = true)]
    async fn a_gesture_stops_at_its_next_step() {
        let swipe = || swipe((10.0, 10.0), (10.0, 200.0), 5_000, 17);
        let all = swipe().len();
        assert_eq!(sent(swipe(), usize::MAX).await, (all, true));
        // Two looks a step: before it, and after its pause.
        assert_eq!(sent(swipe(), 6).await, (3, false));
        // It waited for the simulator, and meanwhile somebody took control.
        assert_eq!(sent(swipe(), 0).await, (0, false));
    }

    #[tokio::test(start_paused = true)]
    async fn a_long_press_stops_soon() {
        let began = tokio::time::Instant::now();
        assert_eq!(sent(tap(1.0, 1.0, 60_000), 3).await, (1, false));
        assert!(began.elapsed() < Duration::from_secs(1));
    }

    #[tokio::test]
    async fn steps_without_a_pause_stop_too() {
        let steps = vec![(json!({}), 0); 10];
        assert_eq!(sent(steps, 4).await, (4, false));
    }
}
