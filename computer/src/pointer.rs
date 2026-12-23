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
/// does: a step every 100 ms, on a line that wavers hardly sooner than this.
const COASTS_MS: i64 = 70;
/// Each of its steps is this much of the one before: `e^(-100/250)`.
const COASTS: f64 = 0.670_32;
/// Two of them in whole pixels, with what is left carried on, are off by less.
const ROUNDED: f64 = 1.7;
/// The first one told by its length alone comes after one of so many pixels.
const TELLS: f64 = 24.0;
/// The desktop's own goes where the finger left it after this long (ms).
pub const RESTS_MS: i64 = 150;
/// What lights up under it is on the live picture within this (ms).
const LIGHTS_UP_MS: i64 = 1_500;
/// As fast as a finger is that the app takes for one in a hurry, or nearly.
const HURRIED: f64 = 0.3;
/// How wide a phone shows a screen, in points: speed is told in them.
const SHOWN_WIDE: f64 = 400.0;

/// One batch of a drag.
#[derive(Debug, Clone, Copy)]
struct Step {
    at: i64,
    /// Pixels of the screen.
    way: (f64, f64),
    /// Points a millisecond.
    speed: f64,
    /// It came right after the one before.
    together: bool,
    /// The finger is gone, it seems, and the app goes on alone. It moved
    /// nothing: the next one says whether that was so.
    coasts: bool,
}

/// `way` is what the app adds by itself after `last`.
fn coasts(last: &Step, way: (f64, f64), since: i64) -> bool {
    if since < COASTS_MS {
        return false;
    }
    let long = last.way.0.hypot(last.way.1);
    let goes_on = (way.0 - COASTS * last.way.0).abs() <= ROUNDED
        && (way.1 - COASTS * last.way.1).abs() <= ROUNDED;
    if goes_on && (last.coasts || long >= TELLS) {
        return true;
    }
    // Its first step comes with the end of the finger's own way: the second is
    // told by the pause on a line that made none before, and by going the same way.
    let part = way.0.hypot(way.1) / long.max(1.0);
    let aside = (way.0 * last.way.1 - way.1 * last.way.0).abs();
    !last.coasts
        && last.together
        && last.speed >= HURRIED
        && (0.35..0.75).contains(&part)
        && aside <= 0.15 * part * long * long
}

/// Where the pointer of a desktop is.
#[derive(Debug, Default, Clone)]
pub struct Pointer {
    /// In parts of the screen, which can take another size; the middle at first.
    at: Option<(f64, f64)>,
    last: Option<Step>,
    /// How often it was moved.
    moves: u64,
    /// Up to which of them a click brought the desktop's own along.
    clicked: u64,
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

    /// How often it was moved: the greater one is the newer place.
    pub fn moves(&self) -> u64 {
        self.moves
    }

    /// It rests since it was moved for the `moves`th time, and the desktop's own
    /// is still to come.
    pub fn is_awaited(&self, moves: u64) -> bool {
        self.moves == moves && moves > self.clicked
    }

    /// The desktop's own is there now.
    pub fn followed(&mut self, now: i64) {
        self.followed = Some(now);
    }

    /// It clicked where it was after `moves`: the desktop's own is there, and
    /// what is there since is no light of the pointer's.
    pub fn clicked(&mut self, moves: u64) {
        self.clicked = moves;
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
    /// one up to 2.5 times further. Whether it moved.
    pub fn push(&mut self, way: (f64, f64), screen: Screen, now: i64) -> bool {
        let (wide, high) = (
            f64::from(screen.width.max(1)),
            f64::from(screen.height.max(1)),
        );
        let far = way.0.hypot(way.1) * SHOWN_WIDE / wide;
        if !far.is_finite() || far == 0.0 {
            return false;
        }
        let last = self.last.filter(|last| now - last.at < RESTED_MS);
        let since = last.map_or(BATCH_MS, |last| now - last.at);
        let speed = far / since.max(BATCH_MS) as f64;
        let coasts = last.is_some_and(|last| coasts(&last, way, since));
        self.last = Some(Step {
            at: now,
            way,
            speed,
            together: since <= TOGETHER_MS,
            coasts,
        });
        if coasts {
            return false;
        }
        // The first step of the app alone comes at once, and is a leap no finger
        // makes. Never less than the finger's own way: a line that wavers has leaps too.
        let most = last
            .filter(|last| last.speed >= HURRIED)
            .map_or(f64::INFINITY, |last| last.speed * 1.3);
        let leap = (most / speed).min(1.0);
        let gain = (leap * (0.6 + 1.2 * speed * leap).clamp(0.8, 2.5)).max(0.8);
        // It was the finger all along: what was held back counts.
        let held = last
            .filter(|last| last.coasts)
            .map_or((0.0, 0.0), |l| l.way);
        let (x, y) = ((way.0 + held.0) * gain, (way.1 + held.1) * gain);
        let (from_x, from_y) = self.at.unwrap_or((0.5, 0.5));
        self.at = Some((
            (from_x - x / wide).clamp(0.0, 1.0),
            (from_y - y / high).clamp(0.0, 1.0),
        ));
        self.moves += 1;
        true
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

    /// The app's side of a drag: a finger at `v` points a second for 300 ms,
    /// and what the app adds after it: six steps of
    /// `v / 4 * (e^(-0.4 i) - e^(-0.4 (i + 1)))`, one every 100 ms. In whole
    /// pixels, a batch every 32 ms and never two under way on a line that takes
    /// `line` ms. How far the pointer went on after the finger, and how far a
    /// list would have, in points.
    fn flick(v: f64, line: impl Fn(i64) -> i64) -> (f64, f64) {
        const LIFTED: i64 = 1_300;
        let mut p = Pointer::default();
        p.put((0, 0), SCREEN);
        let (mut left, mut free, mut before, mut would) = (0.0, 0, None, 0.0);
        for now in 1_000..2_200 {
            if now < LIFTED {
                left += v / 1_000.0;
            } else if (now - LIFTED) % 100 == 0 && now < LIFTED + 600 {
                before.get_or_insert(p.on(SCREEN));
                let i = (now - LIFTED) as f64 / 100.0;
                let step = v / 4.0 * ((-0.4 * i).exp() - (-0.4 * (i + 1.0)).exp());
                left += step;
                would += step;
            }
            // Down and a little to the right, two pixels a point.
            let (x, y) = ((left * 0.4_f64).round(), (left * 1.96_f64).round());
            if now >= free && (x, y) != (0.0, 0.0) {
                p.push((-x, -y), SCREEN, now + line(now) / 2);
                left -= y / 1.96;
                free = now + line(now).max(BATCH_MS);
            }
        }
        let ((x, y), (from_x, from_y)) = (p.on(SCREEN), before.unwrap());
        (
            ((x - from_x) as f64).hypot((y - from_y) as f64) / 2.0,
            would,
        )
    }

    #[test]
    fn it_stops_nearly_where_a_finger_in_a_hurry_let_go() {
        for v in [650.0, 900.0] {
            for (line, most) in [(5, 0.75), (20, 0.75), (45, 0.95), (65, 1.05), (90, 1.05)] {
                let (went, would) = flick(v, |_| line);
                assert!(went < would * most, "{v} {line}: {went} of {would}");
            }
        }
    }

    /// What a finger does counts, however the line wavers.
    #[test]
    fn a_finger_that_slows_down_moves_it_all_the_way() {
        let goes = |batches: &[(f64, i64)]| {
            let mut p = Pointer::default();
            p.put((0, 500), SCREEN);
            let mut now = 1_000;
            for (points, since) in batches {
                now += since;
                p.push((-points * 2.0, 0.0), SCREEN, now);
            }
            let all: f64 = batches.iter().map(|(points, _)| points).sum();
            (f64::from(p.on(SCREEN).0 as i32) / 2.0, all)
        };
        for batches in [
            // Seen on a line of 40 to 100 ms.
            &[
                (2.0, 0),
                (42.0, 58),
                (41.0, 79),
                (33.0, 88),
                (18.0, 77),
                (8.0, 79),
                (6.0, 85),
            ][..],
            // One that looks like the app's until the next.
            &[(20.0, 32), (20.0, 32), (13.0, 90), (9.0, 32), (9.0, 32)],
            &[(20.0, 80), (30.0, 80), (20.0, 80), (18.0, 80), (17.0, 80)],
        ] {
            let (went, all) = goes(batches);
            assert!(went >= all * 0.8 - 1.0, "{went} of {all}: {batches:?}");
        }
        // One that rested and goes on is a finger.
        let mut p = Pointer::default();
        p.put((0, 500), SCREEN);
        let rested = drag(&mut p, 20.0, 3, 1_000) + 150;
        let before = p.on(SCREEN).0;
        drag(&mut p, 5.0, 4, rested);
        assert!(p.on(SCREEN).0 > before + 20);
    }

    #[test]
    fn the_desktops_own_is_awaited_until_it_moves_on_or_clicks() {
        let mut p = Pointer::default();
        assert!(!p.push((0.0, 0.0), SCREEN, 1_000), "nobody moved it");
        assert!(p.push((-9.0, 0.0), SCREEN, 1_032));
        let first = p.moves();
        assert!(p.is_awaited(first));
        assert!(p.push((-9.0, 0.0), SCREEN, 1_064));
        assert!(!p.is_awaited(first) && p.is_awaited(p.moves()));
        // It clicked where the first left it: the second is still to come.
        p.clicked(first);
        assert!(p.is_awaited(p.moves()));
        p.clicked(p.moves());
        assert!(!p.is_awaited(p.moves()));
    }
}
