//! The live picture as a trackpad: a finger pushes the pointer over it, and a
//! tap clicks where the pointer is. The iii app tells a finger's drag as a
//! scroll, a batch every 32 ms with one under way at a time, so the pointer is
//! kept here, and the desktop's own follows once the finger rests: what is
//! under it lights up, and a tap clicks there.

use crate::driver::Screen;

/// A finger that rested this long starts anew (ms).
const RESTED_MS: i64 = 200;
/// The app's own time between two batches (ms).
const BATCH_MS: i64 = 32;
/// Batches of a finger on the move come within this (ms).
const TOGETHER_MS: i64 = 60;
/// The app goes on by itself after a finger that let go in a hurry, as a list
/// does: a step every 100 ms, each shorter than the one before.
const COASTS_MS: i64 = 70;
/// The desktop's own goes where the finger left it after this long (ms).
pub const RESTS_MS: i64 = 150;
/// What lights up under it is on the live picture within this (ms).
const LIGHTS_UP_MS: i64 = 1_500;
/// As fast as a finger is that the app takes for one in a hurry, or nearly.
const HURRIED: f64 = 0.4;
/// How wide a phone shows a screen, in points: speed is told in them.
const SHOWN_WIDE: f64 = 400.0;

/// One batch of a drag.
#[derive(Debug, Clone, Copy)]
struct Step {
    at: i64,
    /// Points a millisecond.
    speed: f64,
    /// It came right after the one before.
    together: bool,
    /// The finger is gone; the app goes on alone.
    coasts: bool,
}

/// Where the pointer of a desktop is.
#[derive(Debug, Default)]
pub struct Pointer {
    /// In parts of the screen, which can take another size; the middle at first.
    at: Option<(f64, f64)>,
    last: Option<Step>,
    /// How often it was moved.
    moves: u64,
    /// When the desktop's own went there by itself.
    followed: Option<i64>,
}

impl Pointer {
    /// The pixel it is on.
    pub fn on(&self, screen: Screen) -> (i64, i64) {
        let (x, y) = self.at.unwrap_or((0.5, 0.5));
        let pixel = |part: f64, side: u32| {
            let last = f64::from(side.saturating_sub(1));
            (part * f64::from(side)).floor().clamp(0.0, last) as i64
        };
        (pixel(x, screen.width), pixel(y, screen.height))
    }

    /// Something was done at `(x, y)`: it is there now.
    pub fn put(&mut self, (x, y): (i64, i64), screen: Screen) {
        // The middle of the pixel: the way back finds the same one.
        let part =
            |at: i64, side: u32| ((at as f64 + 0.5) / f64::from(side.max(1))).clamp(0.0, 1.0);
        self.at = Some((part(x, screen.width), part(y, screen.height)));
        self.last = None;
        self.moves += 1;
        self.followed = None;
    }

    /// How often it was moved: the same number later says that it rests.
    pub fn moves(&self) -> u64 {
        self.moves
    }

    /// The desktop's own is there now.
    pub fn followed(&mut self, now: i64) {
        self.followed = Some(now);
    }

    /// It clicked: what is there since is no light of the pointer's.
    pub fn clicked(&mut self) {
        self.followed = None;
    }

    /// What is under it may look different for the pointer alone, which the
    /// picture a person taps on doesn't show yet.
    pub fn lights_up(&self, now: i64) -> bool {
        self.followed.is_some_and(|at| now - at < LIGHTS_UP_MS)
    }

    /// A finger was dragged, told as the app tells a scroll: `(x, y)` pixels
    /// of the screen, the way the content goes, so the finger went the other
    /// one. A slow finger moves it by about as much, for a small target; a fast
    /// one up to 2.5 times further.
    pub fn push(&mut self, (x, y): (f64, f64), screen: Screen, now: i64) {
        let (wide, high) = (
            f64::from(screen.width.max(1)),
            f64::from(screen.height.max(1)),
        );
        let far = x.hypot(y) * SHOWN_WIDE / wide;
        if !far.is_finite() {
            return;
        }
        self.moves += 1;
        let last = self.last.filter(|last| now - last.at < RESTED_MS);
        let since = last.map_or(BATCH_MS, |last| now - last.at);
        let mut speed = far / since.max(BATCH_MS) as f64;
        let coasts = last.is_some_and(|last| {
            let slower = speed < 0.8 * last.speed;
            since >= COASTS_MS
                && slower
                && (last.coasts || (last.together && last.speed >= HURRIED))
        });
        let mut gain = 0.0;
        if !coasts {
            // The first step of the app alone comes at once, and is a leap no finger makes.
            let most = last
                .filter(|last| last.speed >= HURRIED)
                .map_or(f64::INFINITY, |last| last.speed * 1.3);
            let leap = (most / speed.max(f64::EPSILON)).min(1.0);
            speed *= leap;
            gain = leap * (0.6 + 1.2 * speed).clamp(0.8, 2.5);
        }
        self.last = Some(Step {
            at: now,
            speed: far / since.max(BATCH_MS) as f64,
            together: since <= TOGETHER_MS,
            coasts,
        });
        let (from_x, from_y) = self.at.unwrap_or((0.5, 0.5));
        self.at = Some((
            (from_x - x * gain / wide).clamp(0.0, 1.0),
            (from_y - y * gain / high).clamp(0.0, 1.0),
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Screen = Screen {
        width: 800,
        height: 1000,
    };

    /// Drags `points` a batch of 32 ms, `times` in a row, from `now` on.
    fn drag(p: &mut Pointer, points: f64, times: i64, now: i64) -> i64 {
        for i in 0..times {
            p.push((-points * 2.0, 0.0), SCREEN, now + i * BATCH_MS);
        }
        now + times * BATCH_MS
    }

    #[test]
    fn it_starts_in_the_middle_and_goes_where_the_finger_goes() {
        let mut p = Pointer::default();
        assert_eq!(p.on(SCREEN), (400, 500));
        // The content of a page would go left and up: the finger went right and down.
        p.push((-10.0, -20.0), SCREEN, 1_000);
        let (x, y) = p.on(SCREEN);
        assert!(x > 400 && y > 500, "{x} {y}");
        assert!((y - 500) == 2 * (x - 400), "{x} {y}");
    }

    #[test]
    fn a_fast_finger_goes_further_than_a_slow_one_over_the_same_way() {
        let way = |points: f64, times: i64| {
            let mut p = Pointer::default();
            p.put((0, 500), SCREEN);
            drag(&mut p, points, times, 1_000);
            p.on(SCREEN).0
        };
        let (slow, fast) = (way(2.0, 40), way(20.0, 4));
        assert!((120..=160).contains(&slow), "{slow}");
        assert!(fast > slow + 40, "{fast} {slow}");
    }

    #[test]
    fn it_stays_on_the_screen_and_on_its_place_when_that_takes_another_shape() {
        let mut p = Pointer::default();
        drag(&mut p, 500.0, 5, 1_000);
        assert_eq!(p.on(SCREEN), (799, 500));
        p.push((f64::NAN, 1.0), SCREEN, 2_000);
        assert_eq!(p.on(SCREEN), (799, 500));
        p.put((200, 250), SCREEN);
        assert_eq!(p.on(SCREEN), (200, 250));
        let turned = Screen {
            width: 1600,
            height: 500,
        };
        assert_eq!(p.on(turned), (401, 125));
        for x in 0..800 {
            p.put((x, 999), SCREEN);
            assert_eq!(p.on(SCREEN), (x, 999));
        }
    }

    /// The app flings what is dragged: at `v` points a second, six steps of
    /// `v / 4 * (e^(-0.4 i) - e^(-0.4 (i + 1)))`, one every 100 ms.
    #[test]
    fn it_stops_nearly_where_a_finger_in_a_hurry_let_go() {
        for v in [650.0, 900.0, 1_500.0] {
            let mut p = Pointer::default();
            p.put((0, 500), SCREEN);
            let batch = v / 1_000.0 * BATCH_MS as f64;
            let lifted = drag(&mut p, batch, 3, 1_000);
            let before = p.on(SCREEN).0;
            let mut would = 0.0;
            for i in 0..6 {
                let part = (-0.4 * f64::from(i)).exp() - (-0.4 * f64::from(i + 1)).exp();
                would += v / 4.0 * part;
                p.push(
                    (-v / 4.0 * part * 2.0, 0.0),
                    SCREEN,
                    lifted + i64::from(i) * 100,
                );
            }
            // In points, as the finger's own way.
            let went = f64::from((p.on(SCREEN).0 - before) as i32) / 2.0;
            assert!(went < would * 0.6, "{v}: {went} of {would}");
        }
        // One that rested and goes on is a finger.
        let mut p = Pointer::default();
        p.put((0, 500), SCREEN);
        let rested = drag(&mut p, 20.0, 3, 1_000) + 150;
        let before = p.on(SCREEN).0;
        drag(&mut p, 5.0, 4, rested);
        assert!(p.on(SCREEN).0 > before + 20);
    }
}
