//! Sharp at rest, light in motion: which of the screencast's pictures a
//! viewer that pulls is shown, and when a sharp capture takes their place.
//!
//! Only while the screencast runs lighter than its viewers would have it
//! (`Session::light_cast`), because a viewer's network does not take sharp
//! pictures fast enough (`crate::pace`). Then:
//!
//! - what moves goes out as it comes, light;
//! - `REST` after the last of it, one sharp capture;
//! - a small change over a sharp picture (a caret, a clock, a typed letter)
//!   goes out as the next sharp capture and not as a light picture, or the
//!   page would blur and sharpen at every blink.
//!
//! The observers of `browser::on-frame-event` see none of this: they get
//! every picture of the screencast, and no capture.

use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use tokio::sync::Notify;
use tokio::time::Instant;

/// The page rests when nothing moved for this long.
pub const REST: Duration = Duration::from_millis(250);
/// Between two captures of a page that changes a little all the time.
const BETWEEN: Duration = Duration::from_millis(120);
/// A picture this long after the last one is compared with it; closer
/// together they are movement, and comparing each would cost what it saves.
const APART: Duration = Duration::from_millis(150);
/// A change of up to this share of the picture is a small one.
const SMALL: f64 = 0.08;
/// Pixels to a side of the squares a change is counted in.
const BLOCK: usize = 16;

/// What the page did, as its light pictures tell.
#[derive(Default)]
pub struct Rest {
    inner: Mutex<Inner>,
    /// Something changed: `next` may say otherwise.
    pub changed: Notify,
}

struct Inner {
    /// The last light picture (JPEG, base64), and its pixels once compared.
    last: Option<String>,
    last_at: Instant,
    pixels: Option<Gray>,
    /// Whether the viewers look at a sharp picture.
    sharp: bool,
    /// Pictures that differed from the one before, so far.
    changes: u64,
    /// Times that a capture under way became an old picture: the page moved,
    /// its viewers got a sharp one, or a screencast began.
    moves: u64,
    moved_at: Instant,
    /// `changes` as of the sharp picture shown.
    shown: u64,
    captured_at: Instant,
}

impl Default for Inner {
    fn default() -> Self {
        let now = Instant::now();
        Self {
            last: None,
            last_at: now,
            pixels: None,
            sharp: false,
            changes: 0,
            moves: 0,
            moved_at: now,
            shown: 0,
            captured_at: now,
        }
    }
}

/// What to do next about a sharp picture.
#[derive(Debug, PartialEq)]
pub enum Next {
    /// Nothing: the viewers see the page as it is.
    Nothing,
    At(Instant),
    Now,
}

/// A capture under way, for `Rest::captured`.
pub struct Capture {
    changes: u64,
    moves: u64,
}

impl Rest {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The screencast is as sharp as its viewers want, and this was its
    /// picture.
    pub fn sharp_picture(&self, now: Instant) {
        let mut inner = self.lock();
        inner.last = None;
        inner.pixels = None;
        inner.sharp = true;
        inner.shown = inner.changes;
        inner.moves += 1;
        inner.moved_at = now;
    }

    /// A light picture (a JPEG in base64). True when it goes out as it is.
    pub async fn light_picture(&self, jpeg: &str, now: Instant) -> bool {
        let compare = {
            let mut inner = self.lock();
            // A capture makes the screencast send the same picture again.
            if inner.last.as_deref() == Some(jpeg) {
                return false;
            }
            let apart = now - inner.last_at >= APART;
            inner.last_at = now;
            let last = inner.last.replace(jpeg.to_string());
            let pixels = inner.pixels.take();
            // Without one before it: the first light picture of a page that
            // rests. There is nothing to compare it with, and a capture shows
            // whatever it shows.
            (inner.sharp || apart)
                .then(|| last.map_or(Err(now - inner.moved_at >= REST), |last| Ok((last, pixels))))
        };
        let (small, pixels) = match compare {
            None => (false, None),
            Some(Err(rests)) => (rests, None),
            // Some milliseconds of work: not in the way of what else runs.
            Some(Ok((last, pixels))) => {
                let new = jpeg.to_string();
                let compare = move || {
                    let new = Gray::decode(&new);
                    let old = pixels.or_else(|| Gray::decode(&last));
                    let small =
                        matches!((&old, &new), (Some(old), Some(new)) if old.small_change(new));
                    (small, new)
                };
                tokio::task::spawn_blocking(compare)
                    .await
                    .unwrap_or((false, None))
            }
        };
        let mut inner = self.lock();
        inner.changes += 1;
        if small {
            inner.pixels = pixels;
        } else {
            inner.sharp = false;
            inner.moves += 1;
            inner.moved_at = now;
        }
        // Over a sharp picture the next capture shows a small change; over a
        // light one it goes out, and the page still rests.
        let goes = !inner.sharp;
        drop(inner);
        self.changed.notify_one();
        goes
    }

    pub fn next(&self, now: Instant) -> Next {
        let inner = self.lock();
        if inner.shown == inner.changes {
            return Next::Nothing;
        }
        let at = if inner.sharp {
            inner.captured_at + BETWEEN
        } else {
            inner.moved_at + REST
        };
        if at <= now { Next::Now } else { Next::At(at) }
    }

    pub fn capture(&self) -> Capture {
        let inner = self.lock();
        Capture {
            changes: inner.changes,
            moves: inner.moves,
        }
    }

    /// The capture is there: `show` hands it out, unless the page moved
    /// meanwhile and its viewers already see something newer.
    pub fn captured(&self, capture: &Capture, now: Instant, show: impl FnOnce()) {
        let mut inner = self.lock();
        inner.captured_at = now;
        if inner.moves != capture.moves {
            return;
        }
        inner.sharp = true;
        inner.shown = capture.changes;
        show();
    }

    /// A screencast is about to start: its viewers have seen nothing yet.
    pub fn forget(&self) {
        let mut inner = self.lock();
        inner.last = None;
        inner.pixels = None;
        inner.sharp = false;
        inner.shown = inner.changes;
        inner.moves += 1;
    }

    /// No capture came: the light picture has to do until the next change.
    pub fn give_up(&self) {
        let mut inner = self.lock();
        inner.shown = inner.changes;
    }
}

/// A picture's brightness, a byte per pixel.
struct Gray {
    width: usize,
    pixels: Vec<u8>,
}

impl Gray {
    fn decode(jpeg: &str) -> Option<Self> {
        use base64::Engine as _;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(jpeg)
            .ok()?;
        let picture = image::load_from_memory_with_format(&bytes, image::ImageFormat::Jpeg)
            .ok()?
            .into_luma8();
        Some(Self {
            width: picture.width() as usize,
            pixels: picture.into_raw(),
        })
    }

    /// Whether `new` differs from this one in at most `SMALL` of its squares.
    /// Both come from one encoder, which writes what did not change the same
    /// way twice.
    fn small_change(&self, new: &Self) -> bool {
        if self.width != new.width || self.pixels.len() != new.pixels.len() || self.width == 0 {
            return false;
        }
        let across = self.width.div_ceil(BLOCK);
        let down = (self.pixels.len() / self.width).div_ceil(BLOCK);
        let mut changed = vec![false; across * down];
        let lines = self.pixels.chunks_exact(self.width);
        for (y, (old, new)) in lines.zip(new.pixels.chunks_exact(self.width)).enumerate() {
            if old == new {
                continue;
            }
            for (x, (old, new)) in old.iter().zip(new).enumerate() {
                if old.abs_diff(*new) > 12 {
                    changed[y / BLOCK * across + x / BLOCK] = true;
                }
            }
        }
        let count = changed.iter().filter(|changed| **changed).count();
        count as f64 <= changed.len() as f64 * SMALL
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine as _;

    /// A 320x320 page (400 squares) with a black box of `side` at `at`.
    fn page(at: u32, side: u32) -> String {
        let picture = image::GrayImage::from_fn(320, 320, |x, y| {
            let inside = (at..at + side).contains(&x) && (at..at + side).contains(&y);
            image::Luma([if inside { 0 } else { 240 }])
        });
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 70)
            .encode_image(&picture)
            .unwrap();
        base64::engine::general_purpose::STANDARD.encode(jpeg)
    }

    fn after(from: Instant, ms: u64) -> Instant {
        from + Duration::from_millis(ms)
    }

    /// Whether the capture was shown.
    fn captured(rest: &Rest, capture: &Capture, now: Instant) -> bool {
        let mut shown = false;
        rest.captured(capture, now, || shown = true);
        shown
    }

    /// As Chromium 161 writes a picture of a quality below 90 (`recording.rs`).
    #[test]
    fn a_picture_with_a_scan_for_each_colour_is_read_whole() {
        let jpeg = include_bytes!("../tests/support/chromium-161.jpg");
        let jpeg = base64::engine::general_purpose::STANDARD.encode(jpeg);
        let gray = Gray::decode(&jpeg).unwrap();
        // Red, green, blue and yellow.
        for (x, y, painted) in [(30, 22, 73), (90, 22, 126), (30, 66, 79), (90, 66, 191)] {
            let read = gray.pixels[y * gray.width + x];
            assert!(read.abs_diff(painted) <= 3, "({x}, {y}): {read}");
        }
    }

    #[tokio::test]
    async fn what_moves_goes_out_and_a_sharp_picture_follows_the_last_of_it() {
        let (rest, t) = (Rest::default(), Instant::now());
        assert_eq!(rest.next(t), Next::Nothing);
        for step in 0..5 {
            let at = after(t, 33 * u64::from(step));
            assert!(rest.light_picture(&page(step * 40, 100), at).await);
        }
        let last = after(t, 33 * 4);
        assert_eq!(rest.next(last), Next::At(last + REST));
        assert_eq!(rest.next(last + REST), Next::Now);
        assert!(captured(&rest, &rest.capture(), after(last, 330)));
        assert_eq!(rest.next(after(last, 340)), Next::Nothing);
        // The capture made Chromium send the page again.
        assert!(!rest.light_picture(&page(160, 100), after(last, 350)).await);
        assert_eq!(rest.next(after(last, 360)), Next::Nothing);
    }

    #[tokio::test]
    async fn a_capture_of_a_page_that_moved_on_is_dropped() {
        let (rest, t) = (Rest::default(), Instant::now());
        assert!(rest.light_picture(&page(0, 100), t).await);
        let capture = rest.capture();
        assert!(rest.light_picture(&page(100, 100), after(t, 300)).await);
        assert!(!captured(&rest, &capture, after(t, 350)));
        assert_eq!(rest.next(after(t, 350)), Next::At(after(t, 550)));
        // So is one that a sharp screencast passed, or another one began
        // meanwhile.
        for passes in [
            |rest: &Rest, at| rest.sharp_picture(at),
            |rest: &Rest, _| rest.forget(),
        ] {
            let capture = rest.capture();
            passes(&rest, after(t, 600));
            assert!(!captured(&rest, &capture, after(t, 650)));
            assert!(captured(&rest, &rest.capture(), after(t, 700)));
        }
    }

    #[tokio::test]
    async fn a_small_change_over_a_sharp_picture_waits_for_the_next_capture() {
        let (rest, t) = (Rest::default(), Instant::now());
        rest.light_picture(&page(0, 160), t).await;
        assert!(captured(&rest, &rest.capture(), after(t, 300)));
        // A caret comes.
        assert!(!rest.light_picture(&page(0, 162), after(t, 500)).await);
        assert_eq!(rest.next(after(t, 500)), Next::Now);
        assert!(captured(&rest, &rest.capture(), after(t, 560)));
        assert_eq!(rest.next(after(t, 560)), Next::Nothing);
        // The page turns: that goes out at once.
        assert!(rest.light_picture(&page(100, 200), after(t, 900)).await);
        assert_eq!(rest.next(after(t, 900)), Next::At(after(t, 1150)));
    }

    /// A caret that blinks faster than a capture takes must not keep the page
    /// from its sharp picture.
    #[tokio::test]
    async fn a_small_change_over_a_light_picture_goes_out_and_the_page_still_rests() {
        let (rest, t) = (Rest::default(), Instant::now());
        rest.light_picture(&page(0, 160), t).await;
        let capture = rest.capture();
        assert!(rest.light_picture(&page(0, 162), after(t, 200)).await);
        assert_eq!(rest.next(after(t, 200)), Next::At(after(t, 250)));
        assert!(captured(&rest, &capture, after(t, 260)));
        // It shows the page as it was before the caret: once more.
        assert_eq!(rest.next(after(t, 260)), Next::At(after(t, 380)));
    }

    /// The cast went from sharp to light while the page rested: the sharp
    /// picture stands.
    #[tokio::test]
    async fn the_first_light_picture_of_a_page_at_rest_does_not_blur_it() {
        let (rest, t) = (Rest::default(), Instant::now());
        rest.sharp_picture(t);
        assert!(!rest.light_picture(&page(0, 100), after(t, 400)).await);
        assert_eq!(rest.next(after(t, 400)), Next::Now);
        // In the middle of a movement it goes out.
        rest.sharp_picture(after(t, 1000));
        assert!(rest.light_picture(&page(50, 100), after(t, 1040)).await);
    }

    /// A new screencast: its viewers saw none of the last one's pictures, so
    /// the same one again is new to them, and the page rests already.
    #[tokio::test]
    async fn after_a_new_start_the_same_picture_goes_out_again() {
        let (rest, t) = (Rest::default(), Instant::now());
        rest.light_picture(&page(0, 100), t).await;
        assert!(captured(&rest, &rest.capture(), after(t, 300)));
        rest.forget();
        assert_eq!(rest.next(after(t, 900)), Next::Nothing);
        assert!(rest.light_picture(&page(0, 100), after(t, 1000)).await);
        assert_eq!(rest.next(after(t, 1000)), Next::Now);
    }
}
