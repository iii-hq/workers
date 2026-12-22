//! What a person's tap was aimed at. A finger goes for what a picture showed,
//! and the picture is a little late: a dialog can open, or a page move, while
//! the finger is on its way. A tap that says which picture it was made on
//! (`seen_frame`) lands only when the place under it still looks as it did
//! there. Otherwise nothing is clicked, and the person taps on the new one.
//!
//! Only the place is compared, not the screen: a clock or a film elsewhere
//! never stands in the way of a button. In a place that keeps moving no picture
//! is ever the one that was seen: the person is told so, and their next tap
//! there lands, once, on what that place showed from then on, or right before.
//! A page that took the spinner's place meanwhile is nothing they said yes to,
//! and neither is the one under the dialog that spun.
//!
//! No clock tells a double tap from two taps the network held up: what comes
//! right after a tap is held to what the place shows as well.

use std::collections::VecDeque;
use std::sync::Arc;

use image::RgbImage;

use crate::driver::{Screen, Shot};

/// Nobody goes for what appeared less than this before their tap (ms).
pub const REACTION_MS: i64 = 300;
/// The second tap of a double tap comes within this of the first (ms).
const GESTURE_MS: i64 = 600;
/// No finger taps twice in less (ms): these were made earlier, and the network
/// held them up.
const TOGETHER_MS: i64 = 60;
/// The app shows the same words of a refusal once in this long (ms), and other
/// words at once: a yes to the next tap that is said again sooner nobody reads.
const HUSHED_MS: i64 = 5_000;
/// How long a refused tap is remembered (ms).
const REFUSED_MS: i64 = 10_000;
/// What a place showed this long before "This keeps moving" is what moves there
/// (ms). What it showed earlier can be another page, which a dialog that closes
/// uncovers again.
const MOVED_MS: i64 = 2_000;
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
/// A place that changed this often within [`MOVES_MS`] keeps moving.
const MOVES: usize = 3;
const MOVES_MS: i64 = 5_000;
/// How many pictures, from the newest back, say what a place has shown.
const SHOWN_MOST: usize = 60;

pub type Point = (i64, i64);

/// A tap, as it came.
#[derive(Debug, Clone, Copy)]
pub struct Tap {
    /// The picture it was made on.
    pub seen: u64,
    pub point: Point,
    /// When it reached the worker ([`crate::clock::steady_ms`], as every moment
    /// here).
    pub came: i64,
}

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
    /// The newest picture there was.
    seq: u64,
    /// The person was told that the place keeps moving.
    moving: bool,
}

#[derive(Clone, Copy)]
struct Clicked {
    came: i64,
    at: i64,
    point: Point,
}

/// The pictures a tap can be about, and what became of the last taps.
#[derive(Default)]
pub struct Aim {
    shown: VecDeque<Shown>,
    clicked: Option<Clicked>,
    refused: Option<Refused>,
    /// When a person was last told that their next tap lands.
    promised: Option<i64>,
}

/// Half the side of the place under a finger, in pixels of the screen.
fn reach(screen: Screen) -> i64 {
    (i64::from(screen.width.min(screen.height)) / 40).max(12)
}

fn near(a: Point, b: Point, screen: Screen) -> bool {
    let reach = reach(screen);
    (a.0 - b.0).abs() <= reach && (a.1 - b.1).abs() <= reach
}

/// What a tap was aimed at.
pub struct Aimed {
    /// The picture it was made on: its size is what the point is in.
    pub seen: Shown,
    /// The one the finger went for: `seen`, or the one before when that had
    /// only just come.
    pub picture: Shown,
}

/// What becomes of a tap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Lands,
    /// The place looks different.
    Changed,
    /// It does all the time.
    Moving,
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

    /// The size of the picture numbered `seq`, while it is here.
    pub fn size_of(&self, seq: u64) -> Option<Screen> {
        self.shown.iter().find(|p| p.seq == seq)?.shot.size
    }

    /// What a tap that came at `came` on `seen` was aimed at. `None`: `seen` is
    /// not here any more.
    pub fn aimed(&self, seen: u64, came: i64) -> Option<Aimed> {
        let last = self.shown.iter().position(|p| p.seq == seen)?;
        let picture = self
            .shown
            .iter()
            .take(last + 1)
            .rfind(|p| p.at <= came - REACTION_MS)
            .or(self.shown.front())?;
        Some(Aimed {
            seen: self.shown[last].clone(),
            picture: picture.clone(),
        })
    }

    /// How long to wait before the screen is looked at for a tap (ms). Two that
    /// came together were made apart: the first one gets the time to show what
    /// it did, or the second would land on it unseen.
    pub fn wait(&self, tap: Tap, now: i64) -> i64 {
        self.clicked
            .filter(|last| tap.came - last.came < TOGETHER_MS)
            .map_or(0, |last| (last.at + REACTION_MS - now).max(0))
    }

    /// `tap` landed.
    pub fn clicked(&mut self, tap: Tap, at: i64) {
        self.clicked = Some(Clicked {
            came: tap.came,
            at,
            point: tap.point,
        });
        self.refused = None;
    }

    pub fn refused(&mut self, point: Point, at: i64, moving: bool) {
        if moving && !self.hushed(at) {
            self.promised = Some(at);
        }
        self.refused = Some(Refused {
            at,
            point,
            seq: self.shown.back().map_or(0, |p| p.seq),
            moving,
        });
    }

    /// A yes to the next tap that is said at `at` stays unread.
    fn hushed(&self, at: i64) -> bool {
        self.promised.is_some_and(|said| at - said < HUSHED_MS)
    }

    /// Whether the person can be told at `at` that their next tap at `point`
    /// lands: they read it now, or have read it already.
    pub fn may_promise(&self, point: Point, at: i64, screen: Screen) -> bool {
        !self.hushed(at)
            || self
                .near_refused(point, at, screen)
                .is_some_and(|r| r.moving)
    }

    /// The last refusal, when it was here and not long ago.
    fn near_refused(&self, point: Point, at: i64, screen: Screen) -> Option<&Refused> {
        self.refused
            .as_ref()
            .filter(|r| at - r.at <= REFUSED_MS && near(r.point, point, screen))
    }

    /// What tells whether `tap` may land on `now`, the screen as it is, to be
    /// answered away from the lock.
    pub fn question(&self, aimed: &Aimed, now: Arc<Shot>, tap: Tap, screen: Screen) -> Question {
        // Refused here a moment ago, and they saw a newer picture since.
        let again = self
            .near_refused(tap.point, tap.came, screen)
            .filter(|r| tap.seen > r.seq && tap.came >= r.at + REACTION_MS);
        let last = self.clicked;
        // One a second is enough to see that something keeps moving.
        let from = (tap.came - MOVES_MS).max(last.map_or(0, |last| last.at));
        let mut past: Vec<&Shown> = Vec::new();
        for picture in self.shown.iter().filter(|p| p.at >= from) {
            if past.last().is_none_or(|last| picture.at - last.at >= 1_000) {
                past.push(picture);
            }
        }
        let said = again.filter(|r| r.moving).map(|r| r.at);
        let had = self.shown.iter().rev().filter(|p| {
            said.is_some_and(|said| p.at >= said - MOVED_MS) && p.at <= tap.came - REACTION_MS
        });
        Question {
            aimed: aimed.picture.shot.clone(),
            now,
            had: had.take(SHOWN_MOST).map(|p| p.shot.clone()).collect(),
            goes_on: last.is_some_and(|last| {
                tap.came - last.came <= GESTURE_MS && near(last.point, tap.point, screen)
            }),
            again: again.is_some(),
            anyway: said.is_some(),
            past: past.into_iter().map(|p| p.shot.clone()).collect(),
            point: tap.point,
            screen,
        }
    }
}

pub struct Question {
    aimed: Arc<Shot>,
    now: Arc<Shot>,
    /// It comes right after a tap that landed here.
    goes_on: bool,
    /// The one before it was refused here.
    again: bool,
    /// They were told that this place keeps moving.
    anyway: bool,
    /// What they had time to see since, and right before, the newest first.
    had: Vec<Arc<Shot>>,
    past: Vec<Arc<Shot>>,
    point: Point,
    screen: Screen,
}

impl Question {
    pub fn answer(&self) -> Result<Verdict, String> {
        if self.aimed.bytes == self.now.bytes {
            return Ok(Verdict::Lands);
        }
        let look = |shot: &Shot, reach| place(shot, self.point, reach, self.screen);
        let whole = reach(self.screen);
        let now = look(&self.now, whole)?;
        if !differs(&look(&self.aimed, whole)?, &now) {
            return Ok(Verdict::Lands);
        }
        if self.anyway {
            // Something else is there now: that the place moves is no news.
            return Ok(if self.shown_before(&now)? {
                Verdict::Lands
            } else {
                Verdict::Changed
            });
        }
        // The second tap of a double tap finds what the first one selected.
        if self.goes_on && recoloured(&look(&self.aimed, whole / 2)?, &look(&self.now, whole / 2)?)
        {
            return Ok(Verdict::Lands);
        }
        let mut changes = 0;
        let mut last: Option<RgbImage> = None;
        for shot in &self.past {
            let picture = look(shot, whole)?;
            changes += usize::from(last.is_some_and(|last| differs(&last, &picture)));
            last = Some(picture);
        }
        changes += usize::from(last.is_some_and(|last| differs(&last, &now)));
        Ok(if self.again || changes >= MOVES {
            Verdict::Moving
        } else {
            Verdict::Changed
        })
    }
}

impl Question {
    /// Whether the place has shown `now` already: each of its pixels in some
    /// picture, as two things that move never look the same twice, and no
    /// further from the nearest one than two in a row are from each other.
    fn shown_before(&self, now: &RgbImage) -> Result<bool, String> {
        let all = now.pixels().len();
        let mut new = vec![true; all];
        let (mut nearest, mut apart) = (all, 0);
        let mut last: Option<RgbImage> = None;
        for shot in &self.had {
            let picture = place(shot, self.point, reach(self.screen), self.screen)?;
            if picture.dimensions() != now.dimensions() {
                break;
            }
            nearest = nearest.min(unlike(&picture, now).filter(|unlike| *unlike).count());
            for (new, unlike) in new.iter_mut().zip(unlike(&picture, now)) {
                *new &= unlike;
            }
            if let Some(last) = &last {
                apart = apart.max(unlike(&picture, last).filter(|unlike| *unlike).count());
            }
            let unseen = new.iter().filter(|new| **new).count();
            if few(unseen, all) && nearest <= apart {
                return Ok(true);
            }
            last = Some(picture);
        }
        Ok(false)
    }
}

/// The part of a picture `reach` around `point`, which is in pixels of the
/// screen.
fn place(shot: &Shot, point: Point, reach: i64, screen: Screen) -> Result<RgbImage, String> {
    let picture = image::load_from_memory(&shot.bytes)
        .map_err(|e| format!("the picture of the screen could not be read: {e}"))?;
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
    let changed = unlike(a, b).filter(|unlike| *unlike).count();
    !few(changed, a.pixels().len())
}

/// Each pixel, whether it has another colour in `b`.
fn unlike(a: &RgbImage, b: &RgbImage) -> impl Iterator<Item = bool> {
    let another = |(a, b): (&image::Rgb<u8>, &image::Rgb<u8>)| {
        a.0.iter().zip(b.0).any(|(a, b)| a.abs_diff(b) > COLOUR)
    };
    a.pixels().zip(b.pixels()).map(another)
}

/// So few of the pixels that the place is the same.
fn few(pixels: usize, of: usize) -> bool {
    pixels * 100 <= of * PART
}

/// `b` shows what `a` does in other colours: what is selected, or pressed.
/// Something has to be there to tell it by: a blank place says nothing.
fn recoloured(a: &RgbImage, b: &RgbImage) -> bool {
    const SHADES: usize = 32;
    if a.dimensions() != b.dimensions() || a.pixels().len() == 0 {
        return false;
    }
    let shade = |p: &image::Rgb<u8>| {
        let [r, g, b] = p.0.map(usize::from);
        (r * 3 + g * 6 + b) / 10 * SHADES / 256
    };
    // What each shade of `a` became, on the whole.
    let mut became = [([0u32; 3], 0u32); SHADES];
    for (a, b) in a.pixels().zip(b.pixels()) {
        let (sum, n) = &mut became[shade(a)];
        for (sum, value) in sum.iter_mut().zip(b.0) {
            *sum += u32::from(value);
        }
        *n += 1;
    }
    let mut same = a.clone();
    for pixel in same.pixels_mut() {
        let (sum, n) = became[shade(pixel)];
        pixel.0 = sum.map(|sum| (sum / n) as u8);
    }
    let mut blank = b.clone();
    let first = *b.get_pixel(0, 0);
    blank.pixels_mut().for_each(|p| *p = first);
    !differs(&same, b) && differs(&blank, b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::painted;
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    const SCREEN: Screen = Screen {
        width: 1280,
        height: 800,
    };
    const AT: Point = (400, 300);
    type Box = (u32, u32, u32, u32);

    /// `seq` sent at `at`, blank but for the boxes. Each is painted once: that
    /// takes a while.
    fn shown(seq: u64, at: i64, boxes: &[Box]) -> Shown {
        static PAINTED: Mutex<BTreeMap<Vec<Box>, Arc<Shot>>> = Mutex::new(BTreeMap::new());
        let mut done = PAINTED.lock().unwrap();
        let shot = done.entry(boxes.to_vec());
        let shot = shot.or_insert_with(|| Arc::new(painted(boxes))).clone();
        Shown { seq, at, shot }
    }

    fn tap(seen: u64, came: i64) -> Tap {
        Tap {
            seen,
            point: AT,
            came,
        }
    }

    /// What becomes of a tap at `AT`, with `now` on the screen.
    fn tried(aim: &Aim, seen: u64, came: i64, now: &Shown) -> Verdict {
        let aimed = aim.aimed(seen, came).expect("still here");
        aim.question(&aimed, now.shot.clone(), tap(seen, came), SCREEN)
            .answer()
            .unwrap()
    }

    #[test]
    fn a_tap_lands_while_the_place_under_it_is_the_same() {
        let mut aim = Aim::default();
        let button = (340, 280, 120, 40);
        aim.show(shown(1, 0, &[button]), true);
        let now = |boxes: &[Box]| tried(&aim, 1, 5_000, &shown(2, 5_000, boxes));
        assert_eq!(now(&[button]), Verdict::Lands);
        // Something else moved, or a caret blinks where the finger is.
        assert_eq!(now(&[button, (900, 100, 300, 300)]), Verdict::Lands);
        assert_eq!(now(&[button, (400, 290, 2, 20)]), Verdict::Lands);
        // A dialog is over it now, or the page moved a button's height.
        assert_eq!(now(&[button, (200, 200, 500, 300)]), Verdict::Changed);
        assert_eq!(now(&[(340, 240, 120, 40)]), Verdict::Changed);
    }

    #[test]
    fn what_came_as_the_finger_went_down_is_not_what_it_went_for() {
        let mut aim = Aim::default();
        let dialog = shown(2, 9_900, &[(200, 200, 500, 300)]);
        aim.show(shown(1, 0, &[]), true);
        aim.show(dialog.clone(), true);
        // The phone had the dialog for a tenth of a second.
        assert_eq!(tried(&aim, 2, 10_000, &dialog), Verdict::Changed);
        // Half a second later it is what they tap on.
        assert_eq!(tried(&aim, 2, 10_500, &dialog), Verdict::Lands);
        // And a phone that still has the first picture taps on that one.
        assert_eq!(tried(&aim, 1, 10_500, &dialog), Verdict::Changed);
    }

    /// Two words of a line, on `ground`.
    fn line(ground: Box, words: [u32; 2]) -> Vec<Box> {
        let mut boxes = vec![ground];
        boxes.extend(words.map(|x| (x, 294, 5, 12)));
        boxes
    }

    #[test]
    fn a_double_tap_goes_on_when_its_first_tap_only_coloured_the_place() {
        let mut aim = Aim::default();
        let words = [392, 402];
        // Selected: another ground, the same words.
        let blank = (0, 0, 1_280, 800);
        let row = shown(1, 0, &line((0, 0, 1, 1), words));
        let selected = shown(2, 1_050, &line(blank, words));
        aim.show(row, true);
        aim.clicked(tap(1, 1_000), 1_010);
        assert_eq!(tried(&aim, 1, 1_200, &selected), Verdict::Lands);
        // Something else came to stand there: another button's words.
        let other = shown(2, 1_050, &line(blank, [388, 397]));
        assert_eq!(tried(&aim, 1, 1_200, &other), Verdict::Changed);
        // A blank part of a button that has another colour now says nothing.
        let (green, red) = ((340, 280, 120, 40), (340, 280, 120, 40));
        let mut buttons = Aim::default();
        buttons.show(shown(1, 0, &[green]), true);
        buttons.clicked(tap(1, 1_000), 1_010);
        let red = shown(2, 1_050, &[blank, red]);
        assert_eq!(tried(&buttons, 1, 1_200, &red), Verdict::Changed);
        // Later it is a tap of its own, and somewhere else too.
        assert_eq!(tried(&aim, 1, 1_700, &selected), Verdict::Changed);
        aim.clicked(
            Tap {
                point: (600, 300),
                ..tap(1, 1_000)
            },
            1_010,
        );
        assert_eq!(tried(&aim, 1, 1_200, &selected), Verdict::Changed);
    }

    #[test]
    fn two_taps_that_came_together_were_made_apart() {
        let mut aim = Aim::default();
        assert_eq!(aim.wait(tap(1, 1_000), 1_000), 0);
        aim.clicked(tap(1, 1_000), 1_020);
        // The first one gets the time to show what it did.
        assert_eq!(aim.wait(tap(1, 1_003), 1_030), 290);
        assert_eq!(aim.wait(tap(1, 1_003), 2_000), 0, "it had it");
        assert_eq!(aim.wait(tap(1, 1_150), 1_150), 0, "a double tap");
    }

    /// Something that never rests under the finger.
    fn film(seq: u64, at: i64) -> Shown {
        shown(seq, at, &[(360 + 10 * (seq as u32 % 7), 270, 30, 60)])
    }

    #[test]
    fn a_place_that_never_rests_says_so_and_takes_the_next_tap_once() {
        let mut aim = Aim::default();
        // Five pictures a second, which go round every seven.
        let film = |seq: u64| film(seq, seq as i64 * 200);
        for seq in 1..=27 {
            aim.show(film(seq), true);
        }
        assert_eq!(tried(&aim, 27, 5_500, &film(28)), Verdict::Moving);
        aim.refused(AT, 5_500, true);
        // It is on their screen: a tap before they read it takes nothing back.
        assert!(aim.may_promise(AT, 5_700, SCREEN));
        assert!(!aim.may_promise((600, 300), 5_700, SCREEN));
        // The same tap again, before they could read it, or on that picture.
        aim.show(film(28), true);
        assert_eq!(tried(&aim, 28, 5_700, &film(29)), Verdict::Moving);
        assert_eq!(tried(&aim, 27, 6_500, &film(30)), Verdict::Moving);
        assert_eq!(tried(&aim, 28, 6_500, &film(30)), Verdict::Lands);
        // Once: the next one is held to what they saw again.
        aim.clicked(tap(28, 6_500), 6_510);
        aim.show(film(35), true);
        assert_ne!(tried(&aim, 35, 7_500, &film(37)), Verdict::Lands);
    }

    /// A dialog spins over a page. It closes by itself as the person goes for
    /// "Tap again", and what they had seen of the page long before is under it.
    #[test]
    fn the_yes_to_a_place_that_moves_is_not_one_to_what_was_there_before() {
        let dialog = (200, 200, 500, 300);
        // Of a colour nothing in the dialog has.
        let page = shown(0, 0, &[dialog, dialog, (340, 280, 120, 40)]);
        let button = shown(0, 0, &[dialog, (380, 290, 60, 20)]);
        let bar = |step: u32| shown(0, 0, &[dialog, (372 + 7 * step, 270, 7, 60)]);
        // The page until then, the spinner until 4.8 s, and then a button.
        let tapped = |until: i64| {
            let mut aim = Aim::default();
            for seq in 1..=30 {
                let at = seq as i64 * 200;
                let picture = match at {
                    at if at <= until => page.clone(),
                    at if at <= 4_800 => bar(seq as u32 % 8),
                    _ => button.clone(),
                };
                aim.show(Shown { seq, at, ..picture }, true);
                if at == 4_800 {
                    aim.refused(AT, 4_850, true);
                }
            }
            // On what stands there now it lands either way.
            assert_eq!(tried(&aim, 30, 6_400, &button), Verdict::Lands);
            tried(&aim, 30, 6_400, &page)
        };
        assert_eq!(tapped(2_800), Verdict::Changed);
        // What comes and goes there is what moves.
        assert_eq!(tapped(3_000), Verdict::Lands);
    }

    /// Each of them is a picture to open, while the person waits.
    #[test]
    fn a_tap_is_held_to_so_many_pictures_at_most() {
        let mut aim = Aim::default();
        for seq in 1..=400 {
            aim.show(shown(seq, seq as i64 * 20, &[]), true);
            if seq == 200 {
                aim.refused(AT, 4_000, true);
            }
        }
        let aimed = aim.aimed(400, 8_000).unwrap();
        let now = aimed.seen.shot.clone();
        let question = aim.question(&aimed, now, tap(400, 8_000), SCREEN);
        assert!(question.anyway);
        assert_eq!(question.had.len(), SHOWN_MOST);
        assert!(question.past.len() <= 6);
    }

    /// They read "Tap again: it clicks" of a spinner, and the page
    /// comes before they do.
    #[test]
    fn the_yes_to_a_place_that_moves_is_not_one_to_what_comes_there() {
        // A bar that goes across, a little further on each picture.
        let spinner = |seq: u64, at: i64| {
            let bar = (372 + 7 * (seq as u32 % 8), 270, 7, 60);
            shown(seq, at, &[bar])
        };
        let page = |colour: [u8; 3]| Shown {
            seq: 99,
            at: 0,
            shot: Arc::new(crate::test_support::plain((1280, 800), colour)),
        };
        // `mark` moves too, never twice to the same place.
        let promised = |two: bool| {
            let mut aim = Aim::default();
            for seq in 1..=24 {
                let mut picture = spinner(seq, seq as i64 * 200);
                if two {
                    let bar = (372 + 7 * (seq as u32 % 8), 270, 7, 60);
                    let mark = (372, 280 + 5 * (seq as u32 % 7), 56, 5);
                    picture = shown(seq, seq as i64 * 200, &[bar, mark]);
                }
                aim.show(picture, true);
            }
            aim.refused(AT, 4_850, true);
            for seq in 25..=30 {
                aim.show(spinner(seq, seq as i64 * 200), true);
            }
            aim
        };
        let aim = promised(false);
        assert_eq!(tried(&aim, 30, 6_400, &spinner(27, 0)), Verdict::Lands);
        for colour in [[200, 20, 20], [30, 30, 30]] {
            let now = page(colour);
            assert_eq!(tried(&aim, 30, 6_400, &now), Verdict::Changed, "{colour:?}");
        }
        // Nor had they time to see what came as they went for the spinner.
        let mut late = promised(false);
        let red = page([200, 20, 20]);
        late.show(
            Shown {
                seq: 31,
                at: 6_200,
                ..red.clone()
            },
            true,
        );
        assert_eq!(tried(&late, 31, 6_400, &red), Verdict::Changed);
        assert_eq!(tried(&late, 31, 6_600, &red), Verdict::Lands);

        // No two pictures alike, and yet nothing new: seen piece by piece.
        let aim = promised(true);
        let mixed = shown(98, 0, &[(379, 270, 7, 60), (372, 310, 56, 5)]);
        assert_eq!(tried(&aim, 30, 6_400, &mixed), Verdict::Lands);
        assert_eq!(tried(&aim, 30, 6_400, &red), Verdict::Changed);
        assert_eq!(tried(&aim, 30, 6_400, &page([30; 3])), Verdict::Changed);

        // It flashes: the page is no further from it than its own pictures are
        // from each other.
        let (blue, green) = ([20, 20, 200], [20, 160, 20]);
        let mut flashes = Aim::default();
        for seq in 1..=30 {
            let at = seq as i64 * 200;
            let picture = page(if seq % 2 == 0 { blue } else { green });
            flashes.show(Shown { seq, at, ..picture }, true);
            if seq == 24 {
                flashes.refused(AT, 4_850, true);
            }
        }
        assert_eq!(tried(&flashes, 30, 6_400, &page(green)), Verdict::Lands);
        assert_eq!(tried(&flashes, 30, 6_400, &red), Verdict::Changed);
    }

    #[test]
    fn a_second_refusal_says_that_it_keeps_moving() {
        let mut aim = Aim::default();
        aim.show(film(1, 0), true);
        assert_eq!(tried(&aim, 1, 20_000, &film(3, 20_000)), Verdict::Changed);
        aim.refused(AT, 20_000, false);
        aim.show(film(3, 20_000), true);
        assert_eq!(tried(&aim, 3, 21_000, &film(4, 21_000)), Verdict::Moving);
        // Other words than the last ones: the app shows them at once.
        assert!(aim.may_promise(AT, 21_000, SCREEN));
        // It rested: what they see is what is there.
        assert_eq!(tried(&aim, 3, 21_000, &film(3, 21_000)), Verdict::Lands);
        // Not for ever: that was another moment.
        assert_eq!(tried(&aim, 3, 31_000, &film(4, 31_000)), Verdict::Changed);
    }

    /// The app shows the same words once in 5 s. What would not be read is no
    /// yes to the next tap.
    #[test]
    fn the_same_yes_is_said_again_once_it_is_read_again() {
        let mut aim = Aim::default();
        aim.refused(AT, 20_000, true);
        // There it has been read, and it is not said anew.
        assert!(aim.may_promise(AT, 23_000, SCREEN));
        aim.refused(AT, 23_000, true);
        aim.clicked(tap(3, 24_000), 24_000);
        assert!(!aim.may_promise(AT, 24_999, SCREEN));
        // Other words don't hold it back.
        aim.refused(AT, 24_999, false);
        assert!(aim.may_promise(AT, 25_000, SCREEN));
    }

    #[test]
    fn pictures_stay_only_while_a_tap_can_be_about_them() {
        let mut aim = Aim::default();
        for seq in 1..=5 {
            aim.show(shown(seq, seq as i64 * 100, &[]), false);
        }
        assert!(aim.aimed(4, 1_000).is_none(), "nobody has the wheel");
        assert_eq!(aim.aimed(5, 1_000).unwrap().seen.seq, 5);
        aim.show(shown(6, 1_000, &[]), true);
        aim.show(shown(7, 10_500, &[]), true);
        // 5 was in front of people until a second ago, and 6 still is.
        assert_eq!(aim.shown.len(), 3);
        aim.show(shown(8, 20_600, &[]), true);
        assert_eq!(aim.shown.len(), 2);
        assert!(aim.aimed(6, 20_700).is_none());
    }
}
