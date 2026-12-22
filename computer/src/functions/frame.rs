//! `computer::screencast::start` / `stop` / `computer::frame` — the live-view
//! pipeline behind the console viewport. The worker polls the driver
//! screenshot at the configured fps and keeps ONLY the newest frame per
//! session in memory; after each frame it calls the observable function
//! `computer::on-frame-changed` (a small notification, no image, see
//! `crate::frames`), and `computer::frame` hands out the stored frame
//! without a capture round-trip (initial read, and the read behind every
//! notification). All three are internal console-UI plumbing, not agent
//! surface — agents read the desktop with `computer::screenshot` and
//! `computer::observe`.

use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::invalid;
use crate::session::Session;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ScreencastStartInput {
    pub session_id: String,
    /// Names this viewer: starting again with the same id counts it once, and
    /// only a stop with that id removes it.
    #[serde(default)]
    pub viewer_id: Option<String>,
}

/// Stopping the screencast on an unknown session succeeds.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ScreencastStopInput {
    pub session_id: String,
    /// The `viewer_id` given to start.
    #[serde(default)]
    pub viewer_id: Option<String>,
}

/// Longest `viewer_id` kept.
const MAX_VIEWER_ID_CHARS: usize = 128;

/// The id a start or stop names, if any: blank is none.
pub(crate) fn viewer(viewer_id: Option<&str>) -> Result<Option<&str>, Error> {
    let id = viewer_id.map(str::trim).filter(|id| !id.is_empty());
    if id.is_some_and(|id| id.chars().count() > MAX_VIEWER_ID_CHARS) {
        return Err(invalid(format!(
            "viewer_id is longer than {MAX_VIEWER_ID_CHARS} characters"
        )));
    }
    Ok(id)
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct AckOutput {
    pub ok: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct FrameInput {
    pub session_id: String,
    /// Frame cursor from the previous read; when the newest frame still has
    /// this seq the response omits `frame` (nothing changed).
    #[serde(default)]
    pub since_frame: Option<u64>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct FrameOutput {
    /// Base64 image of the newest frame; absent when `since_frame` is still
    /// current or no frame has arrived yet.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame: Option<String>,
    /// Image mime of the frame bytes.
    pub mime: String,
    pub width: u32,
    pub height: u32,
    pub frame_seq: u64,
    /// Session incarnation in this worker process; `frame_seq` restarts when
    /// it changes. Order frames by `(epoch, frame_seq)`.
    pub epoch: i64,
    pub timestamp: i64,
    /// False when no screencast is running (call screencast::start first).
    pub active: bool,
}

/// The `computer::frame` answer for `session`: the stored frame, or metadata
/// only when `since_frame` is still the newest (or nothing is stored).
pub fn read_latest(session: &Session, since_frame: Option<u64>) -> FrameOutput {
    let active = session.screencast_active();
    match session.latest_frame() {
        Some(f) => {
            // Fast no-change read copies only metadata; the base64 is cloned
            // once, only when a new frame is delivered.
            let unchanged = since_frame == Some(f.frame_seq);
            FrameOutput {
                frame: if unchanged {
                    None
                } else {
                    Some(f.data_b64.clone())
                },
                mime: f.mime.clone(),
                width: f.width,
                height: f.height,
                frame_seq: f.frame_seq,
                epoch: session.epoch,
                timestamp: f.timestamp,
                active,
            }
        }
        None => FrameOutput {
            frame: None,
            mime: "image/png".to_string(),
            width: session.screen().width,
            height: session.screen().height,
            frame_seq: 0,
            epoch: session.epoch,
            timestamp: 0,
            active,
        },
    }
}
