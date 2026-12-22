//! The desktop's size, which a person in control may change to their
//! device's shape. A capture holds `size_lock` for reading and a resize for
//! writing, so a picture is never labelled with a size from the other side of
//! a resize.

use std::sync::atomic::Ordering;

use super::Session;
use crate::driver::{Screen, Shot};

/// The shorter side of a reshaped desktop is at least this, so desktop apps
/// stay usable on a phone's shape.
const MIN_SHORT_SIDE: f64 = 784.0;
/// The longer side of a reshaped desktop at most: the sandbox display's size.
pub const MAX_LONG_SIDE: u32 = 2048;
/// A view size past this, or past `MAX_ASPECT`, is a mistake.
const MAX_VIEW_SIDE: i64 = 8192;
const MAX_ASPECT: i64 = 4;

/// The desktop size for a view of `width` x `height` points: its aspect,
/// scaled up to [`MIN_SHORT_SIDE`], capped at [`MAX_LONG_SIDE`], width a
/// multiple of 8 and height even.
pub fn desktop_size(width: i64, height: i64) -> Result<Screen, String> {
    let sides = 1..=MAX_VIEW_SIDE;
    if !sides.contains(&width) || !sides.contains(&height) {
        return Err(format!("width and height must be 1-{MAX_VIEW_SIDE}"));
    }
    if width.max(height) > MAX_ASPECT * width.min(height) {
        return Err(format!("the aspect must be within {MAX_ASPECT}:1"));
    }
    let (w, h) = (width as f64, height as f64);
    let scale = (MIN_SHORT_SIDE / w.min(h))
        .max(1.0)
        .min(f64::from(MAX_LONG_SIDE) / w.max(h));
    let to = |side: f64, step: f64| ((side * scale / step).round() * step) as u32;
    Ok(Screen {
        width: to(w, 8.0),
        height: to(h, 2.0),
    })
}

impl Session {
    /// The desktop's size now.
    pub fn screen(&self) -> Screen {
        *self.screen.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The size the session started with.
    pub fn original_screen(&self) -> Screen {
        self.original
    }

    /// Capture the desktop with the size it had at that moment.
    pub async fn capture(&self) -> Result<(Shot, Screen), String> {
        let _size = self.size_lock.read().await;
        let shot = self.driver.screenshot().await?;
        Ok((shot, self.screen()))
    }

    /// Reshape the desktop. The caller holds `act_lock`, and the driver is
    /// resizable.
    pub async fn resize(&self, to: Screen) -> Result<(), String> {
        if to == self.screen() {
            return Ok(());
        }
        let _size = self.size_lock.write().await;
        // Set first: a resize that fails half way is still put back.
        self.reshaped.store(true, Ordering::SeqCst);
        self.driver.resize(to).await?;
        *self.screen.lock().unwrap_or_else(|p| p.into_inner()) = to;
        self.frame_soon();
        Ok(())
    }

    /// Back to the size the session started with, when it was changed. The
    /// caller holds `act_lock`.
    pub async fn restore_size(&self) -> Result<(), String> {
        if !self.reshaped.load(Ordering::SeqCst) {
            return Ok(());
        }
        let _size = self.size_lock.write().await;
        self.driver.resize(self.original).await?;
        *self.screen.lock().unwrap_or_else(|p| p.into_inner()) = self.original;
        self.reshaped.store(false, Ordering::SeqCst);
        self.frame_soon();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_view_becomes_a_desktop_of_its_shape() {
        for ((w, h), want) in [
            ((402, 520), (784, 1014)),
            ((874, 402), (1704, 784)),
            ((951, 669), (1112, 784)),
            ((669, 951), (784, 1114)),
            // Already large enough: kept (width on a multiple of 8).
            ((1280, 800), (1280, 800)),
            // The long side caps the scale.
            ((400, 1600), (512, 2048)),
            ((4000, 3000), (2048, 1536)),
        ] {
            let got = desktop_size(w, h).unwrap();
            assert_eq!((got.width, got.height), want, "{w}x{h}");
            assert!(got.width.is_multiple_of(8) && got.height.is_multiple_of(2));
        }
    }

    #[test]
    fn absurd_views_are_refused() {
        for (w, h) in [
            (0, 520),
            (402, 0),
            (-402, 520),
            (8193, 4000),
            (4000, 8193),
            (401, 100),
            (100, 401),
            (i64::MAX, i64::MAX),
        ] {
            assert!(desktop_size(w, h).is_err(), "{w}x{h}");
        }
    }
}
