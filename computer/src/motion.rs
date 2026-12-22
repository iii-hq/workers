//! Whether an act changed the screen, on a screen that also changes by itself.
//! A clock that counts seconds, a spinner or a film would otherwise make every
//! click look like it did something, and nobody would be told that an agent
//! clicks in vain.
//!
//! Pictures from before the act, a while apart, say what was already moving.
//! What differs after it anywhere else is a change, however small and however
//! far from the finger. A place that was moving counts too once it comes to
//! rest on something new. Only what moved before and moves on is left out; with
//! too much of that, or with the finger on it, nothing can be said. Nor can it
//! when nobody saw the screen at rest before, and it moves after the act.

use std::sync::Arc;

use image::RgbImage;

use crate::aim::Point;
use crate::driver::{Screen, Shot};

/// The side of the squares a picture is compared in, in its own pixels.
const SIDE: u32 = 16;
/// How far around a square that moved the same thing may move next, in
/// squares: another digit of the same clock.
const AROUND: usize = 2;
/// How far apart a colour has to be to count. The worker encodes every picture
/// alike, so what did not change is the same to the last bit.
const COLOUR: u8 = 10;
/// A stroke this wide is a caret's (its blur in the picture included).
const CARET: u32 = 10;
/// With more than one part in this many of the screen moving by itself, an act
/// may well have changed something in there.
const TOO_MUCH: usize = 4;

/// Which squares of a screen are meant.
#[derive(Clone, PartialEq, Eq, Debug)]
struct Squares {
    across: usize,
    set: Vec<bool>,
}

impl Squares {
    fn of(width: u32, height: u32) -> Self {
        let across = width.div_ceil(SIDE) as usize;
        Self {
            across,
            set: vec![false; across * height.div_ceil(SIDE) as usize],
        }
    }

    /// Those where `a` and `b`, of one size, differ.
    fn differing(a: &RgbImage, b: &RgbImage) -> Self {
        let mut squares = Self::of(a.width(), a.height());
        let far = |a: &u8, b: &u8| a.abs_diff(*b) > COLOUR;
        let rows = a.as_raw().chunks_exact(a.width() as usize * 3);
        for (y, (a, b)) in rows
            .zip(b.as_raw().chunks_exact(b.width() as usize * 3))
            .enumerate()
        {
            if a == b {
                continue;
            }
            let row = y / SIDE as usize * squares.across;
            let side = SIDE as usize * 3;
            for (x, (a, b)) in a.chunks(side).zip(b.chunks(side)).enumerate() {
                if a.iter().zip(b).any(|(a, b)| far(a, b)) {
                    squares.set[row + x] = true;
                }
            }
        }
        squares
    }

    fn none(&self) -> bool {
        !self.set.contains(&true)
    }

    fn count(&self) -> usize {
        self.set.iter().filter(|on| **on).count()
    }

    fn near(&self, i: usize, by: usize) -> impl Iterator<Item = usize> + '_ {
        let (x, y) = (i % self.across, i / self.across);
        let down = self.set.len() / self.across;
        let rows = y.saturating_sub(by)..(y + by + 1).min(down);
        rows.flat_map(move |row| {
            (x.saturating_sub(by)..(x + by + 1).min(self.across))
                .map(move |column| row * self.across + column)
        })
    }

    fn with_around(&self) -> Self {
        let mut wider = self.clone();
        for i in (0..self.set.len()).filter(|i| self.set[*i]) {
            for near in self.near(i, AROUND) {
                wider.set[near] = true;
            }
        }
        wider
    }

    fn add(&mut self, other: &Self) {
        for (on, more) in self.set.iter_mut().zip(&other.set) {
            *on |= more;
        }
    }

    fn without(&self, other: &Self) -> Self {
        let mut left = self.clone();
        for (on, theirs) in left.set.iter_mut().zip(&other.set) {
            *on &= !theirs;
        }
        left
    }

    /// Whether all that differs between `a` and `b` in these squares is one
    /// upright stroke: a caret, which blinks.
    fn is_caret(&self, a: &RgbImage, b: &RgbImage) -> bool {
        let (mut left, mut right, mut top, mut bottom) = (u32::MAX, 0, u32::MAX, 0);
        for i in (0..self.set.len()).filter(|i| self.set[*i]) {
            let (column, row) = ((i % self.across) as u32, (i / self.across) as u32);
            for y in row * SIDE..((row + 1) * SIDE).min(a.height()) {
                for x in column * SIDE..((column + 1) * SIDE).min(a.width()) {
                    let (a, b) = (a.get_pixel(x, y).0, b.get_pixel(x, y).0);
                    if a.iter().zip(b).any(|(a, b)| a.abs_diff(b) > COLOUR) {
                        (left, right) = (left.min(x), right.max(x));
                        (top, bottom) = (top.min(y), bottom.max(y));
                    }
                }
            }
        }
        left <= right
            && right - left < CARET
            && bottom - top < 4 * SIDE
            && bottom - top > right - left
    }

    fn meets(&self, other: &Self) -> bool {
        self.set.iter().zip(&other.set).any(|(a, b)| *a && *b)
    }

    /// Its parts that don't touch each other.
    fn parts(&self) -> Vec<Self> {
        let mut left = self.clone();
        let mut parts = Vec::new();
        while let Some(start) = left.set.iter().position(|on| *on) {
            let mut part = Self {
                set: vec![false; self.set.len()],
                ..*self
            };
            let mut next = vec![start];
            left.set[start] = false;
            while let Some(i) = next.pop() {
                part.set[i] = true;
                for near in self.near(i, 1) {
                    if std::mem::take(&mut left.set[near]) {
                        next.push(near);
                    }
                }
            }
            parts.push(part);
        }
        parts
    }
}

/// What the looks after an act are held against.
pub struct Motion {
    /// The screen at rest before the act, a while apart.
    rest: Vec<RgbImage>,
    before: RgbImage,
    /// What was moving by itself.
    moving: Squares,
    looks: Vec<RgbImage>,
}

fn open(shot: &Shot) -> Option<RgbImage> {
    Some(image::load_from_memory(&shot.bytes).ok()?.to_rgb8())
}

impl Motion {
    /// `rest`: pictures of the screen at rest from acts; less than two of them
    /// don't say what moves. `before`: right before this act. `None` when they
    /// can't be read: any difference counts then.
    pub fn new(rest: &[Arc<Shot>], before: &Shot) -> Option<Self> {
        let before = open(before)?;
        let mut rest: Vec<_> = rest.iter().filter_map(|shot| open(shot)).collect();
        rest.retain(|picture| picture.dimensions() == before.dimensions());
        let mut moving = Squares::of(before.width(), before.height());
        for pair in rest.windows(2) {
            moving.add(&Squares::differing(&pair[0], &pair[1]));
        }
        Some(Self {
            moving: moving.with_around(),
            rest,
            before,
            looks: Vec::new(),
        })
    }

    /// Whether anybody saw what moves by itself.
    fn known(&self) -> bool {
        self.rest.len() > 1
    }

    /// A look at the screen after the act. True: it changed something, for sure.
    pub fn look(&mut self, shot: &Shot) -> bool {
        let Some(look) = open(shot).filter(|l| l.dimensions() == self.before.dimensions()) else {
            return true;
        };
        let new = Squares::differing(&self.before, &look).without(&self.moving);
        let changed = self.known() && !new.none() && !new.is_caret(&self.before, &look);
        self.looks.push(look);
        changed
    }

    /// After the last look: whether the act changed anything. `None`: nobody
    /// can say.
    pub fn end(&self, point: Option<Point>, screen: Screen) -> Option<bool> {
        let [.., last_but_one, last] = self.looks.as_slice() else {
            return None;
        };
        let after = Squares::differing(&self.before, last);
        let still = Squares::differing(last_but_one, last);
        if !self.known() {
            // What goes on after the act may have gone on before it. What came
            // and stays is new, but for a caret.
            let mut moves = Squares::differing(&self.looks[0], last_but_one);
            moves.add(&still);
            let new = after.without(&moves.with_around());
            let certain = !new.none() && !new.is_caret(&self.before, last);
            return if certain {
                Some(true)
            } else {
                (after.none() && moves.none()).then_some(false)
            };
        }
        // What was moving and came to rest on something new was stopped.
        let as_before: Vec<_> = self
            .rest
            .iter()
            .map(|rest| Squares::differing(rest, last))
            .collect();
        for part in self.moving.parts() {
            if after.meets(&part)
                && !still.meets(&part)
                && as_before.iter().all(|unlike| unlike.meets(&part))
            {
                return Some(true);
            }
        }
        // A caret nobody saw blink: it can be the field that was pressed, or
        // only its time to show.
        let caret = self.looks.iter().any(|look| {
            !Squares::differing(&self.before, look)
                .without(&self.moving)
                .none()
        });
        let under = point.is_some_and(|(x, y)| {
            let square = |at: i64, of: u32, side: u32| {
                let at = at.clamp(0, i64::from(of.max(1)) - 1) as u64;
                (at * u64::from(side) / u64::from(of.max(1)) / u64::from(SIDE)) as usize
            };
            let column = square(x, screen.width, self.before.width());
            let row = square(y, screen.height, self.before.height());
            self.moving
                .set
                .get(row * self.moving.across + column)
                .is_some_and(|on| *on)
        });
        if caret || under || self.moving.count() * TOO_MUCH > self.moving.set.len() {
            return None;
        }
        Some(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::painted;

    type Box = (u32, u32, u32, u32);
    const SCREEN: Screen = Screen {
        width: 1280,
        height: 800,
    };
    const BUTTON: Box = (600, 400, 120, 40);
    const FINGER: Option<Point> = Some((640, 420));

    /// The clock in the corner at `second`.
    fn clock(second: u32) -> Box {
        (1_200 + second * 7 % 40, 8, 8, 14)
    }

    /// Whether the act changed anything: the screen at rest before it, right
    /// before it, and the looks.
    fn changed(rest: &[&[Box]], then: [&[Box]; 4], point: Option<Point>) -> Option<bool> {
        let rest: Vec<_> = rest.iter().map(|p| Arc::new(painted(p))).collect();
        let shots = then.map(painted);
        let mut motion = Motion::new(&rest, &shots[0]).expect("pictures");
        for look in &shots[1..] {
            if motion.look(look) {
                return Some(true);
            }
        }
        motion.end(point, SCREEN)
    }

    /// With `all[0]` and `all[1]` from before the act, and the looks.
    fn after(all: [&[Box]; 5], point: Option<Point>) -> Option<bool> {
        changed(&all[..2], [all[1], all[2], all[3], all[4]], point)
    }

    #[test]
    fn a_clock_that_goes_on_is_nothing_that_was_done() {
        let at = |second| [BUTTON, clock(second)];
        let still = [at(1), at(4), at(4), at(5), at(6)];
        assert_eq!(after(still.each_ref().map(|p| &p[..]), FINGER), Some(false));
        // A line far from the finger that says something else does count.
        let status = (40, 760, 90, 12);
        let told = [BUTTON, clock(5), status];
        let end = [BUTTON, clock(6), status];
        let said: [&[Box]; 5] = [&at(1), &at(4), &at(4), &told, &end];
        assert_eq!(after(said, FINGER), Some(true));
    }

    #[test]
    fn what_was_moving_and_came_to_rest_was_stopped() {
        let film = |n: u32| [BUTTON, (100 + n * 9, 100, 60, 60)];
        let stopped = [film(1), film(5), film(6), film(6), film(6)];
        assert_eq!(
            after(stopped.each_ref().map(|p| &p[..]), FINGER),
            Some(true)
        );
        let goes_on = [film(1), film(5), film(6), film(7), film(8)];
        assert_eq!(
            after(goes_on.each_ref().map(|p| &p[..]), FINGER),
            Some(false)
        );
        // With the finger on it, what it did there can't be told.
        assert_eq!(
            after(goes_on.each_ref().map(|p| &p[..]), Some((150, 130))),
            None
        );
    }

    #[test]
    fn a_caret_that_blinks_is_as_it_was() {
        let caret = (300, 300, 2, 18);
        let (on, off): ([Box; 2], [Box; 1]) = ([BUTTON, caret], [BUTTON]);
        assert_eq!(after([&on, &off, &on, &off, &off], FINGER), Some(false));
        assert_eq!(after([&off, &on, &off, &off, &off], FINGER), Some(false));
    }

    #[test]
    fn nobody_can_say_on_a_screen_that_moves_all_over() {
        // The finger is on none of it: how much of the screen it is decides.
        let film = |n: u32, height: u32| {
            [0, 1, 2, 3, 4, 5, 6, 7].map(|x| (x * 150 + n * 9, 0, 75, height))
        };
        let of = |height| {
            let all = [1, 5, 6, 7, 8].map(|n| film(n, height));
            after(all.each_ref().map(|p| &p[..]), Some((640, 700)))
        };
        assert_eq!(of(390), None);
        assert_eq!(
            of(90),
            Some(false),
            "a strip of it says nothing of the rest"
        );
    }

    #[test]
    fn at_rest_any_change_counts_but_for_a_caret_nobody_knew() {
        let rest: &[&[Box]] = &[&[BUTTON], &[BUTTON]];
        let status = [BUTTON, (40, 760, 9, 12)];
        let told: [&[Box]; 4] = [&[BUTTON], &[BUTTON], &[BUTTON], &status];
        assert_eq!(
            changed(rest, told, FINGER),
            Some(true),
            "however late and small"
        );
        let caret = [BUTTON, (300, 300, 2, 18)];
        let blinks: [&[Box]; 4] = [&[BUTTON], &caret, &[BUTTON], &[BUTTON]];
        assert_eq!(changed(rest, blinks, FINGER), None);
        let still: [&[Box]; 4] = [&[BUTTON]; 4];
        assert_eq!(changed(rest, still, FINGER), Some(false));
    }

    #[test]
    fn where_nobody_saw_it_at_rest_only_what_stays_is_new() {
        let at = |second| [BUTTON, clock(second)];
        let ticks = [at(1), at(1), at(2), at(3)];
        assert_eq!(changed(&[], ticks.each_ref().map(|p| &p[..]), FINGER), None);
        let dialog = |second| [BUTTON, clock(second), (300, 200, 500, 300)];
        let (one, opened) = (at(1), [dialog(1), dialog(2), dialog(3)]);
        let looks: [&[Box]; 4] = [&one, &opened[0], &opened[1], &opened[2]];
        assert_eq!(changed(&[], looks, FINGER), Some(true));
        assert_eq!(changed(&[], [&one; 4], FINGER), Some(false));
    }
}
