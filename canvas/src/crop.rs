//! The place somebody pointed at, cut out of the picture of a screen.

use std::io::Cursor;

use image::imageops::FilterType;
use image::{DynamicImage, ImageFormat, ImageReader, Limits, Rgba, RgbaImage};

use crate::error::{Res, codes, refuse};

/// What is around the point, in points of the screen.
const WIDE: f64 = 640.0;
const TALL: f64 = 480.0;
/// The ring at the point.
const RING: f64 = 16.0;
/// Pixels a side of the cut has at most: more is made smaller by whoever
/// reads it.
const MOST: u32 = 1_280;
/// Memory a picture may take once it is open: a small file can be a huge one.
const ROOM: u64 = 400 * 1024 * 1024;

const PINK: Rgba<u8> = Rgba([255, 0, 110, 255]);
const WHITE: Rgba<u8> = Rgba([255, 255, 255, 255]);

/// A picture, open.
pub struct Picture(DynamicImage);

impl Picture {
    pub fn open(bytes: &[u8]) -> Res<Self> {
        let cant = |why: String| {
            refuse(
                codes::UNSUPPORTED,
                format!("this picture can't be cut: {why}"),
            )
        };
        let mut reader = ImageReader::new(Cursor::new(bytes))
            .with_guessed_format()
            .map_err(|error| cant(error.to_string()))?;
        let mut limits = Limits::default();
        limits.max_alloc = Some(ROOM);
        reader.limits(limits);
        reader
            .decode()
            .map(Self)
            .map_err(|error| cant(error.to_string()))
    }

    /// What is around a point, as a PNG with a ring at the point. `at` is in
    /// fractions of the screen, which is `size` points large.
    pub fn around(&self, at: (f64, f64), size: (i32, i32)) -> Res<Vec<u8>> {
        let (wide, tall) = (f64::from(self.0.width()), f64::from(self.0.height()));
        let scale = (
            wide / f64::from(size.0.max(1)),
            tall / f64::from(size.1.max(1)),
        );
        let point = (at.0.clamp(0.0, 1.0) * wide, at.1.clamp(0.0, 1.0) * tall);
        let (x, w) = span(point.0, WIDE * scale.0, wide);
        let (y, h) = span(point.1, TALL * scale.1, tall);
        let mut cut = self.0.crop_imm(x, y, w, h);
        let mut less = 1.0;
        if w.max(h) > MOST {
            cut = cut.resize(MOST, MOST, FilterType::Triangle);
            less = f64::from(cut.width()) / f64::from(w);
        }
        let mut cut = cut.into_rgba8();
        let centre = (
            (point.0 - f64::from(x)) * less,
            (point.1 - f64::from(y)) * less,
        );
        ring(&mut cut, centre, scale.0 * less);
        let mut bytes = Cursor::new(Vec::new());
        cut.write_to(&mut bytes, ImageFormat::Png)
            .map_err(|error| {
                refuse(
                    codes::UNSUPPORTED,
                    format!("this picture can't be cut: {error}"),
                )
            })?;
        Ok(bytes.into_inner())
    }
}

/// `most` pixels with the point in the middle, moved so that all of them are
/// in the picture.
fn span(point: f64, most: f64, all: f64) -> (u32, u32) {
    let long = most.min(all).max(1.0);
    let from = (point - long / 2.0).clamp(0.0, all - long);
    (from.floor() as u32, long.floor().max(1.0) as u32)
}

/// Pink with white on both sides, so that it is seen over anything.
fn ring(picture: &mut RgbaImage, centre: (f64, f64), scale: f64) {
    let (radius, thick) = ((RING * scale).max(8.0), (3.0 * scale).max(2.0));
    let edge = thick * 0.6;
    let far = radius + thick + edge;
    let reach = |middle: f64, all: u32| {
        let from = (middle - far).floor().max(0.0) as u32;
        let to = (middle + far).ceil().clamp(0.0, f64::from(all)) as u32;
        from..to
    };
    let (rows, columns) = (
        reach(centre.1, picture.height()),
        reach(centre.0, picture.width()),
    );
    for y in rows {
        for x in columns.clone() {
            let away = (f64::from(x) + 0.5 - centre.0).hypot(f64::from(y) + 0.5 - centre.1);
            if (radius..radius + thick).contains(&away) {
                picture.put_pixel(x, y, PINK);
            } else if (radius - edge..far).contains(&away) {
                picture.put_pixel(x, y, WHITE);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(w: u32, h: u32) -> Picture {
        let paint = |x: u32, _| Rgba([if x < w / 2 { 0 } else { 200 }, 0, 0, 255]);
        Picture(RgbaImage::from_fn(w, h, paint).into())
    }

    fn cut(picture: &Picture, at: (f64, f64), size: (i32, i32)) -> RgbaImage {
        let bytes = picture.around(at, size).unwrap();
        image::load_from_memory(&bytes).unwrap().into_rgba8()
    }

    fn middle_of_the_ring(cut: &RgbaImage) -> (f64, f64) {
        let pink: Vec<_> = cut
            .enumerate_pixels()
            .filter(|(_, _, p)| **p == PINK)
            .collect();
        let sum = |of: fn(&(u32, u32, &Rgba<u8>)) -> u32| {
            pink.iter().map(|p| f64::from(of(p)) + 0.5).sum::<f64>() / pink.len() as f64
        };
        (sum(|p| p.0), sum(|p| p.1))
    }

    #[test]
    fn the_ring_is_where_the_note_points() {
        // A phone at twice its size: all its width, and what is around.
        let phone = picture(780, 1_688);
        let near = |(x, y): (f64, f64), to: (f64, f64)| {
            assert!(
                (x - to.0).abs() < 1.5 && (y - to.1).abs() < 1.5,
                "{x} {y} for {to:?}"
            );
        };
        let one = cut(&phone, (0.5, 0.5), (390, 844));
        assert_eq!(one.dimensions(), (780, 960));
        near(middle_of_the_ring(&one), (390.0, 480.0));
        let low = cut(&phone, (0.25, 0.9), (390, 844));
        near(
            middle_of_the_ring(&low),
            (195.0, 1_519.2 - (1_688.0 - 960.0)),
        );
        // Larger than anybody reads.
        let large = cut(&picture(5_760, 3_600), (0.5, 0.5), (1_440, 900));
        assert_eq!(large.dimensions(), (1_280, 960));
        near(middle_of_the_ring(&large), (640.0, 480.0));
    }

    #[test]
    fn the_edges_and_what_is_no_picture() {
        let small = picture(40, 30);
        for at in [(0.0, 0.0), (1.0, 1.0), (-3.0, 9.0)] {
            assert_eq!(cut(&small, at, (40, 30)).dimensions(), (40, 30));
        }
        assert_eq!(
            cut(&picture(1, 1), (0.5, 0.5), (390, 844)).dimensions(),
            (1, 1)
        );
        assert!(Picture::open(b"no").is_err());
        // The head of a picture that would take 40 GB.
        let huge = crate::page::kind::tests::png(100_000, 100_000);
        assert!(Picture::open(&huge).is_err());
    }
}
