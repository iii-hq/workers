//! Where somebody pressed the page, drawn into its film for a moment. Into the
//! film alone: the page, the live view and the thumbnails have nothing of it.
//!
//! It is drawn on the picture that ffmpeg is about to get, so it is where the
//! press was at any density, however the film fits that picture into its size.
//! Without a press a film costs what it did. While a mark shows, each new picture
//! is decoded and encoded once more, on a thread of its own: 10 ms at 780 x 1688,
//! 40 ms at 2880 x 1800, of the 66 there are.

use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;

use image::{ImageFormat, RgbImage};
use jpeg_encoder::{ColorType, Encoder, SamplingFactor};
use tokio::time::Instant;

use super::clock::Film;
use super::moments::Moments;
use crate::field::By;
use crate::session::{LatestFrame, Session, Tab};

/// How long a mark shows.
const SHOWS: Duration = Duration::from_millis(600);
/// Its radius in pixels of the page, or this part of the page's width: a wide
/// page is watched small.
const RADIUS: f64 = 20.0;
const RADIUS_OF_WIDTH: f64 = 1.0 / 64.0;
/// The ring around it, as a part of its radius.
const RING: f64 = 0.18;
/// Light inside a dark ring: one of them is seen on any page.
const LIGHT: (u8, f64) = (255, 0.45);
const DARK: (u8, f64) = (20, 0.75);
/// More than two hands press in the time one shows.
const MOST: usize = 24;
/// The quality of a picture that a mark was drawn on: nobody sees that it was
/// encoded twice.
const QUALITY: u8 = 95;

/// A place on the picture of a page, as parts of it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spot {
    x: f64,
    y: f64,
    /// As a part of the width.
    radius: f64,
    /// The page's width by its height.
    shape: f64,
}

impl Spot {
    /// `x` and `y` are parts of a picture of `page`, which is in CSS pixels. None
    /// outside it.
    pub fn new(x: f64, y: f64, page: (f64, f64)) -> Option<Self> {
        let is_on = |part: f64| (0.0..=1.0).contains(&part);
        let shape = page.0 / page.1;
        (is_on(x) && is_on(y) && shape.is_finite() && shape > 0.0).then(|| Self {
            x,
            y,
            radius: (RADIUS / page.0).max(RADIUS_OF_WIDTH),
            shape,
        })
    }

    /// Whether a picture is still of the page that was pressed: at another size
    /// nobody knows where that place is now.
    fn is_of(&self, picture: &RgbImage) -> bool {
        let shape = f64::from(picture.width()) / f64::from(picture.height().max(1));
        (shape / self.shape - 1.0).abs() < 0.02
    }

    fn is_near(&self, other: &Self) -> bool {
        let (across, down) = (self.x - other.x, (self.y - other.y) / self.shape);
        across.hypot(down) < self.radius
    }

    fn draw(&self, picture: &mut RgbImage) {
        let (width, height) = (f64::from(picture.width()), f64::from(picture.height()));
        let (x, y, radius) = (self.x * width, self.y * height, self.radius * width);
        let from = |at: f64| (at - radius - 1.0).max(0.0) as u32;
        let to = |at: f64, side: u32| ((at + radius + 1.0) as u32 + 1).min(side);
        for row in from(y)..to(y, picture.height()) {
            for column in from(x)..to(x, picture.width()) {
                let far = (f64::from(column) + 0.5 - x).hypot(f64::from(row) + 0.5 - y);
                // How much of the pixel is within this far: its edge is smooth.
                let within = |edge: f64| (edge - far + 0.5).clamp(0.0, 1.0);
                let inner = within(radius * (1.0 - RING));
                let ring = within(radius) - inner;
                for colour in &mut picture.get_pixel_mut(column, row).0 {
                    let mut now = f64::from(*colour);
                    for ((to, strength), part) in [(DARK, ring), (LIGHT, inner)] {
                        now += (f64::from(to) - now) * strength * part;
                    }
                    *colour = now.round() as u8;
                }
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Tap {
    spot: Spot,
    /// When the film first showed it: one that ffmpeg made wait shows as long.
    shown: Option<Instant>,
}

struct State {
    taps: Vec<Tap>,
    /// Something could not be drawn: nothing is any more.
    fails: bool,
    /// The recording is asked to stop, though its last pictures may still wait.
    stops: bool,
}

/// What a film is told of while it is made.
pub struct Marks {
    tells_of_a_person: bool,
    pub moments: Arc<Moments>,
    state: Mutex<State>,
}

impl Marks {
    /// `tells_of_a_person`: also of what a person presses, and not of agents alone.
    pub fn new(tells_of_a_person: bool, moments: Arc<Moments>) -> Arc<Self> {
        Arc::new(Self {
            tells_of_a_person,
            moments,
            state: Mutex::new(State {
                taps: Vec::new(),
                fails: false,
                stops: false,
            }),
        })
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The page is pressed there now.
    pub fn press(&self, by: By, spot: Spot) {
        let mut state = self.state();
        if state.stops {
            return;
        }
        if by == By::Person {
            if !self.tells_of_a_person {
                return;
            }
            self.moments.tap(Instant::now());
        }
        // The second of a double click takes the place of the first.
        state.taps.retain(|tap| !tap.spot.is_near(&spot));
        if state.taps.len() == MOST {
            state.taps.remove(0);
        }
        state.taps.push(Tap { spot, shown: None });
    }

    /// The page has another size: nobody knows where on it a place is that was
    /// pressed before. The last picture of a film that stops is of before.
    pub(crate) fn is_resized(&self) {
        let mut state = self.state();
        if !state.stops {
            state.taps.clear();
        }
    }

    /// What is pressed from now on is not of the film.
    pub(super) fn stops(&self) {
        self.state().stops = true;
    }

    /// Those that show now.
    fn showing(&self, now: Instant) -> Vec<Spot> {
        let mut state = self.state();
        if state.fails {
            return Vec::new();
        }
        let over = |tap: &Tap| tap.shown.is_some_and(|shown| now - shown >= SHOWS);
        state.taps.retain(|tap| !over(tap));
        let show = |tap: &mut Tap| {
            tap.shown.get_or_insert(now);
            tap.spot
        };
        state.taps.iter_mut().map(show).collect()
    }
}

/// A picture with marks, for as long as it is the newest one.
struct Drawn {
    of: Arc<Vec<u8>>,
    spots: Vec<Spot>,
    picture: Vec<u8>,
}

/// A film that shows the marks.
pub struct Marked<F> {
    film: F,
    marks: Arc<Marks>,
    /// Called once, when the marks can't be drawn.
    failed: Option<Box<dyn FnOnce() + Send>>,
    last: Option<Drawn>,
}

impl<F: Film> Marked<F> {
    pub fn new(film: F, marks: Arc<Marks>, failed: impl FnOnce() + Send + 'static) -> Self {
        Self {
            film,
            marks,
            failed: Some(Box::new(failed)),
            last: None,
        }
    }

    /// Have the picture with those marks as `last`. The error is for one that they
    /// can't be drawn on.
    async fn draw(&mut self, picture: &[u8], spots: Vec<Spot>) -> Result<(), String> {
        let is_it = |last: &Drawn| last.spots == spots && *last.of == picture;
        if self.last.as_ref().is_some_and(is_it) {
            return Ok(());
        }
        let of = Arc::new(picture.to_vec());
        let (jpeg, on) = (of.clone(), spots.clone());
        let drawing = tokio::task::spawn_blocking(move || drawn(&jpeg, &on));
        let picture = drawing.await.map_err(|e| e.to_string())??;
        self.last = Some(Drawn { of, spots, picture });
        Ok(())
    }
}

impl<F: Film> Film for Marked<F> {
    async fn put(&mut self, slot: u64, picture: &[u8]) -> std::io::Result<()> {
        let now = Instant::now();
        self.marks.moments.begins(now);
        let spots = self.marks.showing(now);
        if spots.is_empty() {
            self.last = None;
            return self.film.put(slot, picture).await;
        }
        if let Err(error) = self.draw(picture, spots).await {
            tracing::warn!(%error, "a recording goes on without the marks of what is pressed");
            self.last = None;
            self.marks.state().fails = true;
            if let Some(failed) = self.failed.take() {
                failed();
            }
        }
        let drawn = self.last.as_ref().map(|last| last.picture.as_slice());
        self.film.put(slot, drawn.unwrap_or(picture)).await
    }
}

/// The JPEG with marks at those places of it.
fn drawn(jpeg: &[u8], spots: &[Spot]) -> Result<Vec<u8>, String> {
    let picture = image::load_from_memory_with_format(jpeg, ImageFormat::Jpeg);
    let mut picture = picture.map_err(|e| e.to_string())?.into_rgb8();
    let spots: Vec<&Spot> = spots.iter().filter(|spot| spot.is_of(&picture)).collect();
    if spots.is_empty() {
        return Ok(jpeg.to_vec());
    }
    for spot in spots {
        spot.draw(&mut picture);
    }
    let side = |side: u32| u16::try_from(side).map_err(|e| e.to_string());
    let (width, height) = (side(picture.width())?, side(picture.height())?);
    let mut marked = Vec::new();
    let mut encoder = Encoder::new(&mut marked, QUALITY);
    // As Chromium's.
    encoder.set_sampling_factor(SamplingFactor::R_4_2_0);
    encoder
        .encode(&picture, width, height, ColorType::Rgb)
        .map_err(|e| e.to_string())?;
    Ok(marked)
}

impl Tab {
    /// A film of it is made from now on, until that is gone.
    pub(super) fn is_filmed(&self, marks: Weak<Marks>) {
        *self.film.lock().unwrap_or_else(|p| p.into_inner()) = marks;
    }

    pub(crate) fn film(&self) -> Option<Arc<Marks>> {
        let film = self.film.lock().unwrap_or_else(|p| p.into_inner());
        film.upgrade()
    }
}

impl Session {
    /// Somebody presses the page there now, in the pixels that CDP takes: they are
    /// the page's, which shows them larger or smaller as it is zoomed, and count from
    /// the corner of what is seen of it.
    pub fn is_pressed(&self, by: By, x: f64, y: f64) {
        self.film_shows(by, |newest| {
            let shown = &newest.frame.metadata;
            let zoom = shown.page_scale_factor;
            let part = |at: f64, side: f64| at * zoom / side;
            Some((part(x, shown.device_width), part(y, shown.device_height)))
        });
    }

    /// The same as parts of the picture that a person watches, on a page that was
    /// `size` as they pressed it.
    pub fn is_pressed_on_picture(&self, by: By, x: f64, y: f64, size: (u32, u32)) {
        self.film_shows(by, |newest| {
            ((newest.width(), newest.height()) == size).then_some((x, y))
        });
    }

    /// `place` finds it on the newest picture. That is of the page as it is now, or
    /// nobody knows: while a resize is on its way nothing is told.
    fn film_shows(&self, by: By, place: impl FnOnce(&LatestFrame) -> Option<(f64, f64)>) {
        let Some(marks) = self.tab.film() else {
            return;
        };
        if !self.has_fresh_frame(None) {
            return;
        }
        let Some(newest) = self.newest_frame() else {
            return;
        };
        let shown = &newest.frame.metadata;
        let page = (shown.device_width, shown.device_height);
        let spot = place(&newest).and_then(|(x, y)| Spot::new(x, y, page));
        if let Some(spot) = spot {
            marks.press(by, spot);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    const PAGE: (f64, f64) = (200.0, 400.0);

    /// A film that keeps its last picture.
    #[derive(Default)]
    struct Last(Vec<u8>);

    impl Film for Last {
        async fn put(&mut self, _: u64, picture: &[u8]) -> std::io::Result<()> {
            self.0 = picture.to_vec();
            Ok(())
        }
    }

    fn page_of(colour: u8, (width, height): (f64, f64)) -> Vec<u8> {
        let page = RgbImage::from_pixel(width as u32, height as u32, image::Rgb([colour; 3]));
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 70)
            .encode_image(&page)
            .unwrap();
        jpeg
    }

    struct Filmed {
        film: Marked<Last>,
        marks: Arc<Marks>,
        failed: Arc<AtomicUsize>,
    }

    impl Filmed {
        fn new() -> Self {
            let marks = Marks::new(true, moments());
            let failed = Arc::new(AtomicUsize::new(0));
            let count = failed.clone();
            let fails = move || {
                count.fetch_add(1, Ordering::Relaxed);
            };
            Self {
                film: Marked::new(Last::default(), marks.clone(), fails),
                marks,
                failed,
            }
        }

        fn press(&self, x: f64, y: f64) {
            self.marks.press(By::Agent, spot(x, y));
        }

        /// What the film gets for a picture.
        async fn shows(&mut self, picture: &[u8]) -> Vec<u8> {
            self.film.put(0, picture).await.unwrap();
            self.film.film.0.clone()
        }
    }

    fn moments() -> Arc<Moments> {
        Arc::new(Moments::new(false))
    }

    fn spot(x: f64, y: f64) -> Spot {
        Spot::new(x, y, PAGE).expect("on the page")
    }

    fn at(jpeg: &[u8], x: u32, y: u32) -> u8 {
        let picture = image::load_from_memory(jpeg).unwrap().into_luma8();
        picture.get_pixel(x, y).0[0]
    }

    #[tokio::test(start_paused = true)]
    async fn a_mark_shows_for_a_moment_on_light_and_on_dark_pages() {
        for (page, middle, ring) in [(255, 255, 79), (0, 115, 15)] {
            let mut filmed = Filmed::new();
            let picture = page_of(page, PAGE);
            assert_eq!(filmed.shows(&picture).await, picture, "nobody pressed");
            filmed.press(0.5, 0.25);
            let marked = filmed.shows(&picture).await;
            assert!(at(&marked, 100, 100).abs_diff(middle) <= 4);
            // Its ring is 3.6 px wide, up to 20 from the middle.
            assert!(at(&marked, 100, 118).abs_diff(ring) <= 12);
            for (x, y) in [(100, 125), (125, 100), (10, 10), (100, 300)] {
                assert!(at(&marked, x, y).abs_diff(page) <= 2, "{x} {y}");
            }
            tokio::time::advance(SHOWS / 2).await;
            assert_eq!(filmed.shows(&picture).await, marked);
            tokio::time::advance(SHOWS / 2).await;
            assert_eq!(filmed.shows(&picture).await, picture, "it is over");
        }
    }

    /// ffmpeg may not take a picture for longer than a mark shows.
    #[tokio::test(start_paused = true)]
    async fn a_mark_that_had_to_wait_shows_as_long() {
        let mut filmed = Filmed::new();
        let picture = page_of(255, PAGE);
        filmed.press(0.5, 0.5);
        tokio::time::advance(SHOWS * 5).await;
        assert_ne!(filmed.shows(&picture).await, picture);
        tokio::time::advance(SHOWS).await;
        assert_eq!(filmed.shows(&picture).await, picture);
    }

    #[tokio::test]
    async fn a_mark_is_of_the_page_as_it_was_pressed() {
        let mut filmed = Filmed::new();
        filmed.press(0.5, 0.5);
        // Sharper, and turned round.
        let sharp = page_of(255, (PAGE.0 * 2.0, PAGE.1 * 2.0));
        let marked = filmed.shows(&sharp).await;
        assert!(at(&marked, 200, 400 + 36) < 100);
        assert_eq!(at(&marked, 200, 400 + 44), 255);
        let turned = page_of(255, (PAGE.1, PAGE.0));
        assert_eq!(filmed.shows(&turned).await, turned);
        assert_eq!(filmed.failed.load(Ordering::Relaxed), 0);
    }

    #[tokio::test]
    async fn a_resize_ends_the_marks_that_show() {
        let mut filmed = Filmed::new();
        let picture = page_of(255, PAGE);
        filmed.press(0.5, 0.5);
        assert_ne!(filmed.shows(&picture).await, picture);
        filmed.marks.is_resized();
        // Of the same shape, so the picture doesn't tell.
        let larger = page_of(255, (PAGE.0 * 1.5, PAGE.1 * 1.5));
        assert_eq!(filmed.shows(&larger).await, larger);
    }

    // The last pictures of a film may wait for ffmpeg long after the stop.
    #[test]
    fn what_is_pressed_after_the_stop_is_not_in_the_film() {
        let marks = Marks::new(true, moments());
        marks.press(By::Agent, spot(0.5, 0.5));
        marks.stops();
        for by in [By::Person, By::Agent] {
            marks.press(by, spot(0.2, 0.2));
        }
        marks.is_resized();
        assert_eq!(marks.showing(Instant::now()), [spot(0.5, 0.5)]);
        assert_eq!(marks.moments.all(), []);
    }

    #[tokio::test]
    async fn a_picture_that_cannot_be_drawn_on_ends_the_marks_and_not_the_film() {
        let mut filmed = Filmed::new();
        filmed.press(0.5, 0.5);
        assert_eq!(filmed.shows(b"no picture").await, b"no picture");
        filmed.press(0.2, 0.2);
        let picture = page_of(255, PAGE);
        assert_eq!(filmed.shows(&picture).await, picture);
        assert_eq!(filmed.shows(b"nor this").await, b"nor this");
        assert_eq!(filmed.failed.load(Ordering::Relaxed), 1, "told once");
    }

    #[test]
    fn what_a_person_presses_is_in_their_own_film_alone() {
        for (tells, times) in [(true, 1), (false, 0)] {
            let marks = Marks::new(tells, moments());
            let shown = || marks.showing(Instant::now()).len();
            marks.press(By::Person, spot(0.5, 0.5));
            assert_eq!((shown(), marks.moments.all().len()), (times, times));
            // An agent's press is told by its step.
            marks.press(By::Agent, spot(0.2, 0.2));
            assert_eq!((shown(), marks.moments.all().len()), (times + 1, times));
        }
    }

    #[test]
    fn a_double_click_is_one_mark_and_many_fingers_are_not_endless() {
        let marks = Marks::new(true, moments());
        let shown = || marks.showing(Instant::now()).len();
        marks.press(By::Agent, spot(0.5, 0.5));
        marks.press(By::Agent, spot(0.51, 0.505));
        assert_eq!(shown(), 1);
        marks.press(By::Agent, spot(0.8, 0.5));
        assert_eq!(shown(), 2);
        for n in 0..100 {
            marks.press(
                By::Agent,
                spot(f64::from(n % 10) / 9.0, f64::from(n / 10) / 9.0),
            );
        }
        assert_eq!(shown(), MOST);
        for (x, y) in [(-0.1, 0.5), (0.5, 1.1), (f64::NAN, 0.5)] {
            assert_eq!(Spot::new(x, y, PAGE), None);
        }
        assert_eq!(Spot::new(0.5, 0.5, (0.0, 0.0)), None);
    }
}
