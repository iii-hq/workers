//! `browser::stream::start` / `answer` / `renew` / `stop` — the WebRTC live
//! view (`live_view: webrtc`). The worker only signals: Chromium captures
//! the tab from its compositor and sends it to the viewer peer-to-peer
//! (see `crate::live`), and the viewer's input comes back on the same
//! connection's data channels. Console-UI plumbing, not agent surface.
//!
//! A stream is a named viewer with a lease, like a named screencast viewer
//! (`browser::screencast::start` with `viewer_id`): it keeps the tab awake
//! and counts as a pane for `browser::resize`, and it lapses unless
//! `browser::stream::renew` comes in time.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::frame::{
    DEFAULT_LEASE_MS, MAX_LEASE_MS, MAX_SCALE, MAX_VIEWER_ID_LEN, MIN_LEASE_MS, MIN_SCALE,
};

#[derive(Debug, Deserialize, JsonSchema)]
pub struct StreamStartInput {
    pub session_id: String,
    /// Names the viewer (up to 128 characters). Starting again with the same
    /// id replaces that viewer's stream (a reconnect).
    pub viewer_id: String,
    /// Frame pixels the viewer wants per CSS pixel (0.5..3, default 1): its
    /// screen's density. Held to the `frame_density` setting.
    #[serde(default)]
    pub scale: Option<f64>,
    /// How long the stream lives without a renew (ms; default 20000, held
    /// to 5000..120000).
    #[serde(default)]
    pub lease_ms: Option<u64>,
    /// The viewer's screen in CSS px: the largest its pane can grow to.
    /// The capture is opened that large, so a pane resized up to it never
    /// needs a new one (a new capture freezes the picture for a moment).
    #[serde(default)]
    pub screen_width: Option<u32>,
    #[serde(default)]
    pub screen_height: Option<u32>,
}

/// A start's validated request.
#[derive(Debug, Clone, PartialEq)]
pub struct StreamRequest {
    pub viewer_id: String,
    pub lease_ms: u64,
    pub scale: f64,
    /// The viewer's screen (CSS px), held to the viewport limits.
    pub screen: Option<(u32, u32)>,
}

impl StreamStartInput {
    pub fn request(&self) -> Result<StreamRequest, String> {
        Ok(StreamRequest {
            viewer_id: viewer_id(&self.viewer_id)?,
            lease_ms: lease_ms(self.lease_ms),
            scale: scale(self.scale),
            screen: match (self.screen_width, self.screen_height) {
                (Some(width), Some(height)) if width > 0 && height > 0 => {
                    Some((super::resize::clamp(width), super::resize::clamp(height)))
                }
                _ => None,
            },
        })
    }
}

/// The viewer id, trimmed, or why it is unusable.
pub fn viewer_id(raw: &str) -> Result<String, String> {
    let id = raw.trim();
    if id.is_empty() {
        return Err("viewer_id must not be empty".to_string());
    }
    if id.chars().count() > MAX_VIEWER_ID_LEN {
        return Err(format!(
            "viewer_id is longer than {MAX_VIEWER_ID_LEN} characters"
        ));
    }
    Ok(id.to_string())
}

pub fn lease_ms(requested: Option<u64>) -> u64 {
    requested
        .unwrap_or(DEFAULT_LEASE_MS)
        .clamp(MIN_LEASE_MS, MAX_LEASE_MS)
}

pub fn scale(requested: Option<f64>) -> f64 {
    match requested {
        Some(scale) if scale.is_finite() => scale.clamp(MIN_SCALE, MAX_SCALE),
        _ => 1.0,
    }
}

/// The offer a viewer answers with `browser::stream::answer`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StreamStartOutput {
    pub stream_id: String,
    /// The SDP offer (non-trickle: every candidate is in it).
    pub sdp: String,
    /// The page's viewport in CSS pixels: the coordinate space of the input
    /// the viewer sends back. Later changes arrive on the data channel.
    pub width: u32,
    pub height: u32,
    /// Pixel size the frames are captured at (viewport x density).
    pub frame_width: u32,
    pub frame_height: u32,
    /// False on a read-only session: the picture streams, input is ignored.
    pub input: bool,
    /// The ICE servers the worker's side uses; the viewer should use the
    /// same ones (empty on a local machine).
    pub ice_servers: Vec<serde_json::Value>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct StreamAnswerInput {
    pub session_id: String,
    pub viewer_id: String,
    /// The viewer's SDP answer, with its candidates.
    pub sdp: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct StreamRenewInput {
    pub session_id: String,
    pub viewer_id: String,
    /// The viewer's current density (it may have moved to another screen).
    #[serde(default)]
    pub scale: Option<f64>,
    #[serde(default)]
    pub lease_ms: Option<u64>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct StreamRenewOutput {
    /// False when the stream is gone (ended, lapsed, the tab slept): start
    /// a new one.
    pub alive: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct StreamStopInput {
    /// Stopping on an unknown session or viewer succeeds.
    pub session_id: String,
    pub viewer_id: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_start_defaults_and_clamps_its_lease_and_scale() {
        let start = |lease_ms, scale| StreamStartInput {
            session_id: "b1".to_string(),
            viewer_id: " pane-1 ".to_string(),
            scale,
            lease_ms,
            screen_width: None,
            screen_height: None,
        };
        let request = start(None, None).request().unwrap();
        assert_eq!(request.viewer_id, "pane-1");
        assert_eq!(request.lease_ms, DEFAULT_LEASE_MS);
        assert_eq!(request.scale, 1.0);
        let request = start(Some(1), Some(9.0)).request().unwrap();
        assert_eq!(request.lease_ms, MIN_LEASE_MS);
        assert_eq!(request.scale, MAX_SCALE);
        let request = start(Some(u64::MAX), Some(f64::NAN)).request().unwrap();
        assert_eq!(request.lease_ms, MAX_LEASE_MS);
        assert_eq!(request.scale, 1.0);
        assert_eq!(request.screen, None);
    }

    #[test]
    fn a_start_keeps_the_viewers_screen_within_the_viewport_limits() {
        let start = |width, height| StreamStartInput {
            session_id: "b1".to_string(),
            viewer_id: "pane-1".to_string(),
            scale: None,
            lease_ms: None,
            screen_width: width,
            screen_height: height,
        };
        assert_eq!(
            start(Some(1512), Some(982)).request().unwrap().screen,
            Some((1512, 982))
        );
        assert_eq!(
            start(Some(1_000_000), Some(1)).request().unwrap().screen,
            Some((
                super::super::resize::clamp(1_000_000),
                super::super::resize::clamp(1)
            ))
        );
        assert_eq!(start(Some(1512), None).request().unwrap().screen, None);
        assert_eq!(start(Some(0), Some(900)).request().unwrap().screen, None);
    }

    #[test]
    fn an_empty_or_overlong_viewer_id_is_refused() {
        assert!(viewer_id("  ").is_err());
        assert!(viewer_id(&"v".repeat(MAX_VIEWER_ID_LEN + 1)).is_err());
        assert_eq!(viewer_id("v").unwrap(), "v");
    }
}
