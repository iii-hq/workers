//! What a person's tap was aimed at. A finger goes for what a picture showed,
//! and the picture is a little late: a dialog can open, or a page move, while
//! the finger is on its way. A tap that says which picture it was made on
//! (`seen_frame`) lands only when the place under it still looks as it did
//! there. Otherwise nothing is clicked, and the person taps on the new one.
//!
//! Only the place is compared, not the screen: a clock or a film elsewhere
//! never stands in the way of a button.

use std::collections::VecDeque;
use std::sync::Arc;

use image::RgbImage;

use crate::driver::{Screen, Shot};

/// Nobody goes for what appeared less than this before their tap (ms).
const REACTION_MS: i64 = 300;
/// A tap this soon after the last one, at the same place, goes on with it: a
/// double tap, or a button pressed again and again (ms).
const GESTURE_MS: i64 = 600;
/// How long a refused tap is remembered (ms).
const REFUSED_MS: i64 = 10_000;
/// How long the pictures a person may still have in front of them are kept
/// (ms), and how many bytes of them.
const KEEP_MS: i64 = 10_000;
const KEEP_BYTES: usize = 32 * 1024 * 1024;
/// How far apart a colour has to be to count: less is what JPEG makes of the
/// same thing twice.
const COLOUR: u8 = 40;
/// The part of the place that has to be different, in hundredths: a caret
/// that blinks is less.
const PART: usize = 4;

pub type Point = (i64, i64);

/// A picture viewers were sent.
#[derive(Clone)]
pub struct Shown {
    pub seq: u64,
    pub at: i64,
    pub shot: Arc<Shot>,
}

struct Refused {
    at: i64,
    point: Point,
    /// The newest picture there was, and the screen the tap was held against.
    seq: u64,
    shot: Arc<Shot>,
}

/// The pictures a tap can be about, and what became of the last taps.
#[derive(Default)]
pub struct Aim {
    shown: VecDeque<Shown>,
    clicked: Option<(i64, Point)>,
    refused: Option<Refused>,
}

/// Half the side of the place under a finger, in pixels of the screen.
fn reach(screen: Screen) -> i64 {
    (i64::from(screen.width.min(screen.height)) / 40).max(12)
}

fn near(a: Point, b: Point, screen: Screen) -> bool {
    let reach = reach(screen);
    (a.0 - b.0).abs() <= reach && (a.1 - b.1).abs() <= reach
}

impl Aim {
    /// A picture is about to be sent. The ones before it stay for a while only
    /// when `taps` can come: while somebody has the wheel.
    pub fn show(&mut self, picture: Shown, taps: bool) {
        let now = picture.at;
        self.shown.push_back(picture);
        let mut bytes: usize = self.shown.iter().map(|p| p.shot.byte_len()).sum();
        while self.shown.len() > 1
            && (!taps || self.shown[1].at < now - KEEP_MS || bytes > KEEP_BYTES)
        {
            bytes -= self
                .shown
                .pop_front()
                .map_or(0, |gone| gone.shot.byte_len());
        }
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// The picture a tap at `now` on `seen` was aimed at: `seen` itself, or
    /// the one before when it had only just come. `None`: `seen` is not here
    /// any more.
    pub fn aimed(&self, seen: u64, now: i64) -> Option<Shown> {
        let last = self.shown.iter().position(|p| p.seq == seen)?;
        self.shown
            .iter()
            .take(last + 1)
            .rfind(|p| p.at <= now - REACTION_MS)
            .or(self.shown.front())
            .cloned()
    }

    /// The person is still at it: the last tap was here, a moment ago.
    pub fn goes_on(&self, point: Point, now: i64, screen: Screen) -> bool {
        self.clicked
            .is_some_and(|(at, last)| now - at <= GESTURE_MS && near(last, point, screen))
    }

    pub fn clicked(&mut self, point: Point, at: i64) {
        self.clicked = Some((at, point));
        self.refused = None;
    }

    pub fn refused(&mut self, point: Point, at: i64, shot: Arc<Shot>) {
        let seq = self.shown.back().map_or(0, |p| p.seq);
        self.refused = Some(Refused {
            at,
            point,
            seq,
            shot,
        });
    }

    /// The screen a tap here was refused for, when `aimed` is a newer picture.
    fn before(&self, aimed: &Shown, point: Point, now: i64, screen: Screen) -> Option<Arc<Shot>> {
        self.refused
            .as_ref()
            .filter(|r| now - r.at <= REFUSED_MS && near(r.point, point, screen))
            .filter(|r| aimed.seq > r.seq)
            .map(|r| r.shot.clone())
    }

    /// What tells whether the place changed, to be answered away from the lock.
    pub fn question(
        &self,
        aimed: Shown,
        now: Arc<Shot>,
        point: Point,
        at: i64,
        screen: Screen,
    ) -> Question {
        Question {
            before: self.before(&aimed, point, at, screen),
            aimed: aimed.shot,
            now,
            point,
            screen,
        }
    }
}

pub struct Question {
    before: Option<Arc<Shot>>,
    aimed: Arc<Shot>,
    now: Arc<Shot>,
    point: Point,
    screen: Screen,
}

impl Question {
    /// Whether a tap may land. A place that never rests, a film's, was already
    /// refused once and is another again in what the person saw since: they
    /// know, and mean it.
    pub fn lands(&self) -> Result<bool, String> {
        if self.aimed.bytes == self.now.bytes {
            return Ok(true);
        }
        let look = |shot: &Shot| place(shot, self.point, self.screen);
        let aimed = look(&self.aimed)?;
        if !differs(&aimed, &look(&self.now)?) {
            return Ok(true);
        }
        match &self.before {
            Some(before) => Ok(differs(&look(before)?, &aimed)),
            None => Ok(false),
        }
    }
}

/// The part of a picture around `point`, which is in pixels of the screen.
fn place(shot: &Shot, point: Point, screen: Screen) -> Result<RgbImage, String> {
    let picture = image::load_from_memory(&shot.bytes)
        .map_err(|e| format!("the picture of the screen could not be read: {e}"))?;
    let reach = reach(screen);
    let side = |at: i64, screen: u32, picture: u32| {
        let scale = f64::from(picture) / f64::from(screen.max(1));
        let end =
            |at: i64| ((at as f64 * scale).round() as i64).clamp(0, i64::from(picture)) as u32;
        let (from, to) = (end(at - reach), end(at + reach));
        (from, to - from)
    };
    let (x, width) = side(point.0, screen.width, picture.width());
    let (y, height) = side(point.1, screen.height, picture.height());
    Ok(picture.crop_imm(x, y, width, height).to_rgb8())
}

fn differs(a: &RgbImage, b: &RgbImage) -> bool {
    if a.dimensions() != b.dimensions() {
        return true;
    }
    let changed = a
        .pixels()
        .zip(b.pixels())
        .filter(|(a, b)| a.0.iter().zip(b.0).any(|(a, b)| a.abs_diff(b) > COLOUR))
        .count();
    changed * 100 > a.pixels().len() * PART
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::painted;

    const SCREEN: Screen = Screen {
        width: 1280,
        height: 800,
    };
    const AT: Point = (400, 300);

    /// `seq` sent at `at`, blank but for the boxes.
    fn shown(seq: u64, at: i64, boxes: &[(u32, u32, u32, u32)]) -> Shown {
        Shown {
            seq,
            at,
            shot: Arc::new(painted(boxes)),
        }
    }

    fn lands(aim: &Aim, seen: u64, at: i64, now: &Shown) -> bool {
        let aimed = aim.aimed(seen, at).expect("still here");
        aim.question(aimed, now.shot.clone(), AT, at, SCREEN)
            .lands()
            .unwrap()
    }

    #[test]
    fn a_tap_lands_while_the_place_under_it_is_the_same() {
        let mut aim = Aim::default();
        let button = (340, 280, 120, 40);
        aim.show(shown(1, 0, &[button]), true);
        assert!(lands(&aim, 1, 5_000, &shown(2, 5_000, &[button])));
        // Something else moved, or a caret blinks where the finger is.
        let elsewhere = [button, (900, 100, 300, 300)];
        assert!(lands(&aim, 1, 5_000, &shown(2, 5_000, &elsewhere)));
        let caret = [button, (400, 290, 2, 20)];
        assert!(lands(&aim, 1, 5_000, &shown(2, 5_000, &caret)));
        // A dialog is over it now, or the page moved a button's height.
        let dialog = [button, (200, 200, 500, 300)];
        assert!(!lands(&aim, 1, 5_000, &shown(2, 5_000, &dialog)));
        assert!(!lands(
            &aim,
            1,
            5_000,
            &shown(2, 5_000, &[(340, 240, 120, 40)])
        ));
    }

    #[test]
    fn what_came_as_the_finger_went_down_is_not_what_it_went_for() {
        let mut aim = Aim::default();
        let dialog = shown(2, 9_900, &[(200, 200, 500, 300)]);
        aim.show(shown(1, 0, &[]), true);
        aim.show(dialog.clone(), true);
        // The phone had the dialog for a tenth of a second.
        assert!(!lands(&aim, 2, 10_000, &dialog));
        // Half a second later it is what they tap on.
        assert!(lands(&aim, 2, 10_500, &dialog));
        // And a phone that still has the first picture taps on that one.
        assert!(!lands(&aim, 1, 10_500, &dialog));
    }

    #[test]
    fn a_double_tap_is_one_gesture() {
        let mut aim = Aim::default();
        aim.clicked(AT, 1_000);
        assert!(aim.goes_on((405, 296), 1_300, SCREEN));
        assert!(!aim.goes_on((405, 296), 1_700, SCREEN), "too late");
        assert!(!aim.goes_on((600, 300), 1_300, SCREEN), "somewhere else");
    }

    #[test]
    fn a_place_that_never_rests_takes_a_second_tap() {
        let mut aim = Aim::default();
        let film = |seq: u64, at| shown(seq, at, &[(360 + 10 * (seq as u32 % 7), 270, 30, 60)]);
        aim.show(film(1, 0), true);
        assert!(!lands(&aim, 1, 1_000, &film(3, 1_000)));
        aim.show(film(3, 1_000), true);
        aim.refused(AT, 1_000, film(3, 1_000).shot);
        // The same tap again, on the same picture: refused as before.
        assert!(!lands(&aim, 1, 1_100, &film(4, 1_100)));
        aim.show(film(5, 1_500), true);
        assert!(lands(&aim, 5, 2_000, &film(6, 2_000)));
        // What was refused once and rested since is held to what it shows.
        aim.show(film(3, 2_500), true);
        aim.shown.back_mut().unwrap().seq = 7;
        assert!(!lands(&aim, 7, 3_000, &film(6, 3_000)));
        // Not for ever: that was another moment.
        assert!(!lands(&aim, 5, 12_000, &film(6, 12_000)));
    }

    #[test]
    fn pictures_stay_only_while_a_tap_can_be_about_them() {
        let mut aim = Aim::default();
        for seq in 1..=5 {
            aim.show(shown(seq, seq as i64 * 100, &[]), false);
        }
        assert!(aim.aimed(4, 1_000).is_none(), "nobody has the wheel");
        assert_eq!(aim.aimed(5, 1_000).unwrap().seq, 5);
        aim.show(shown(6, 1_000, &[]), true);
        aim.show(shown(7, 10_500, &[]), true);
        // 5 was in front of people until a second ago, and 6 still is.
        assert_eq!(aim.shown.len(), 3);
        aim.show(shown(8, 20_600, &[]), true);
        assert_eq!(aim.shown.len(), 2);
        assert!(aim.aimed(6, 20_700).is_none());
    }
}
