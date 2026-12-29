//! `browser::recording::*` — record a tab's page to a video, and the
//! recordings the worker keeps until somebody decides about them. The work
//! is in `crate::recorder`; a recording is named by its id everywhere, never
//! by a path.

use std::sync::Arc;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{get_session, guard_closed, handler_err};
use crate::person::Asking;
use crate::recorder::encoder::Format;
use crate::recorder::keep;
use crate::recorder::library::{MAX_READ_BYTES, RecordingInfo, not_found};
use crate::session::Sessions;

pub const RECORDING_START_ID: &str = "browser::recording::start";
pub const RECORDING_START_DESC: &str = "Record a tab's page to a video (mp4, or webm), in real time, whether or not anybody \
     watches it. Without `path` the worker keeps the video until somebody decides about it \
     (browser::recording::list, read, keep, delete). Pictures only, no sound; a tab resized \
     meanwhile is fitted into the first size. Needs ffmpeg: browser::doctor says beforehand \
     (`recording_available`).";
pub const RECORDING_STOP_ID: &str = "browser::recording::stop";
pub const RECORDING_STOP_DESC: &str = "Stop a tab's recording, wait for its video, and return it: id, absolute path, length and \
     pictures in the file. An error when there is no whole video, with ffmpeg's own words and \
     what was kept of it. A recording that ended because its tab closed is returned too, by the \
     first stop after that. Stopping when nothing is recording returns ok=false.";
pub const RECORDING_LIST_ID: &str = "browser::recording::list";
pub const RECORDING_LIST_DESC: &str = "The recordings the worker knows, newest first, the one being recorded included with its \
     length so far. `session_id` keeps one tab's.";
pub const RECORDING_GET_ID: &str = "browser::recording::get";
pub const RECORDING_GET_DESC: &str =
    "One recording by its id, with its still as a data URI when it has one.";
pub const RECORDING_READ_ID: &str = "browser::recording::read";
pub const RECORDING_READ_DESC: &str = "Bytes of a recording's video by range, base64, at most 768 KiB a call; `size` is the whole \
     file's. The shape the iii app's Video and Image take as a file ({ fn, payload, key }). \
     `poster: true` reads its still instead.";
pub const RECORDING_DELETE_ID: &str = "browser::recording::delete";
pub const RECORDING_DELETE_DESC: &str = "Delete a recording for good. A video in a folder the caller chose stays there; only the \
     worker's record of it goes. A copy in Storage stays too.";
pub const RECORDING_KEEP_ID: &str = "browser::recording::keep";
pub const RECORDING_KEEP_DESC: &str = "Put a recording in Storage and return where: bucket, key and the iii://storage/... link that \
     opens it in the iii apps. Without `bucket` it goes to the only one that takes files. \
     Needs the storage worker. The worker's own copy stays until it is deleted.";

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RecordingStartInput {
    pub session_id: String,
    /// Where to put the video: an absolute path in a folder that exists,
    /// ending in the format's name. A file that is there is replaced when
    /// the recording stops, and only by a whole video. Left out, the worker
    /// keeps it.
    #[serde(default)]
    pub path: Option<String>,
    /// `mp4` (H.264, the default: plays everywhere) or `webm` (VP9). Left
    /// out, the ending of `path` decides.
    #[serde(default)]
    pub format: Option<String>,
    /// Who asked for it, for the list of recordings.
    #[serde(default)]
    pub requested_by: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct RecordingStartOutput {
    pub ok: bool,
    /// Names it in every other browser::recording function.
    pub recording_id: String,
    /// Where the video will be once it is stopped, absolute.
    pub path: String,
    pub format: Format,
    /// The video's size in pixels, fixed by the first picture.
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RecordingStopInput {
    pub session_id: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct RecordingStopOutput {
    /// False when no recording was running.
    pub ok: bool,
    /// The video, absolute.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// How long the video is, milliseconds.
    pub duration_ms: i64,
    /// Pictures in the file.
    pub frames: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recording: Option<RecordingInfo>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct RecordingListInput {
    /// Only this tab's recordings.
    #[serde(default)]
    pub session_id: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct RecordingListOutput {
    /// Newest first.
    pub recordings: Vec<RecordingInfo>,
    /// Bytes of the videos in the worker's own folder.
    pub total_bytes: u64,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RecordingGetInput {
    pub recording_id: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct RecordingGetOutput {
    pub recording: RecordingInfo,
    /// Its first picture, small: a `data:image/jpeg` URI.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub poster: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RecordingReadInput {
    pub recording_id: String,
    /// Read the still instead of the video.
    #[serde(default)]
    pub poster: bool,
    /// First byte wanted.
    #[serde(default)]
    pub offset: u64,
    /// Bytes wanted, at most 786432 (768 KiB), which is also what a call
    /// without it gets.
    #[serde(default)]
    pub length: Option<u64>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct RecordingReadOutput {
    /// The bytes, base64. Empty past the end of the file.
    pub data: String,
    /// The whole file's length in bytes.
    pub size: u64,
    /// `video/mp4`, `video/webm`, or `image/jpeg` for the still.
    pub mime: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RecordingDeleteInput {
    pub recording_id: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct RecordingDeleteOutput {
    pub ok: bool,
    /// The video's file was deleted. False when it is in a folder the caller
    /// chose, or was gone already.
    pub video_deleted: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RecordingKeepInput {
    pub recording_id: String,
    /// A bucket of the storage worker, by its name there.
    #[serde(default)]
    pub bucket: Option<String>,
    /// The folder in the bucket; `recordings` when left out, an empty string
    /// for the bucket's top.
    #[serde(default)]
    pub folder: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct RecordingKeepOutput {
    pub ok: bool,
    pub bucket: String,
    pub key: String,
    /// `iii://storage/<bucket>/<key>`: what to show the person.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uri: Option<String>,
    pub size_bytes: u64,
}

/// Run what touches the disk off the async threads.
async fn on_disk<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, Error> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| handler_err(e.to_string()))?
        .map_err(handler_err)
}

/// Agents, and whoever calls for others, are told of no recording from a
/// profile that is closed to them: it is as if it weren't there.
async fn guard_recording(sessions: &Sessions, by: &Asking, id: &str) -> Result<(), Error> {
    let closed = |r: &RecordingInfo| r.recording_id == id && sessions.recording_closed(r);
    if sessions.recordings.any(closed) && by.is_for_others(&sessions.iii).await {
        return Err(handler_err(not_found(id)));
    }
    Ok(())
}

pub fn register(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    iii.register_function(
        RECORDING_START_ID,
        RegisterFunction::new_async(move |req: RecordingStartInput| {
            let sx = sx.clone();
            async move {
                let by = Asking::now();
                let session = get_session(&sx, &req.session_id).await?;
                let info = sx
                    .start_recording(
                        &session,
                        req.format.as_deref(),
                        req.path.as_deref(),
                        req.requested_by,
                    )
                    .await
                    .map_err(handler_err)?;
                // The profile may have been closed to agents meanwhile, before
                // there was a recording to stop.
                if let Err(refused) = guard_closed(&sx, &by, &session.id).await {
                    let _ = sx.stop_recording(&session.id).await;
                    return Err(refused);
                }
                Ok::<_, Error>(RecordingStartOutput {
                    ok: true,
                    recording_id: info.recording_id,
                    path: info.path,
                    format: info.format,
                    width: info.width,
                    height: info.height,
                })
            }
        })
        .description(RECORDING_START_DESC),
    );

    let sx = sessions.clone();
    iii.register_function(
        RECORDING_STOP_ID,
        RegisterFunction::new_async(move |req: RecordingStopInput| {
            let sx = sx.clone();
            async move {
                let by = Asking::now();
                guard_closed(&sx, &by, &req.session_id).await?;
                // The tab may be gone, and its last recording not told yet.
                let closed = sx.tab(&req.session_id).is_none()
                    && sx
                        .recordings
                        .any(|r| r.session_id == req.session_id && sx.recording_closed(r));
                let stopped = if closed && by.is_for_others(&sx.iii).await {
                    None
                } else {
                    sx.stop_recording(&req.session_id).await
                };
                let info = stopped.transpose().map_err(handler_err)?;
                Ok::<_, Error>(RecordingStopOutput {
                    ok: info.is_some(),
                    path: info.as_ref().map(|info| info.path.clone()),
                    duration_ms: info.as_ref().map_or(0, |info| info.duration_ms),
                    frames: info.as_ref().map_or(0, |info| info.frames),
                    recording: info,
                })
            }
        })
        .description(RECORDING_STOP_DESC),
    );

    let sx = sessions.clone();
    iii.register_function(
        RECORDING_LIST_ID,
        RegisterFunction::new_async(move |req: RecordingListInput| {
            let sx = sx.clone();
            async move {
                let for_others = Asking::now().is_for_others(&sx.iii).await;
                on_disk(move || {
                    let mut recordings = sx.recordings.list(req.session_id.as_deref());
                    recordings.retain(|r| !for_others || !sx.recording_closed(r));
                    let total_bytes = recordings
                        .iter()
                        .filter(|info| info.in_worker && !info.missing)
                        .map(|info| info.size_bytes)
                        .sum();
                    Ok(RecordingListOutput {
                        recordings,
                        total_bytes,
                    })
                })
                .await
            }
        })
        .description(RECORDING_LIST_DESC),
    );

    let sx = sessions.clone();
    iii.register_function(
        RECORDING_GET_ID,
        RegisterFunction::new_async(move |req: RecordingGetInput| {
            let sx = sx.clone();
            async move {
                guard_recording(&sx, &Asking::now(), &req.recording_id).await?;
                on_disk(move || {
                    let recording = sx.recordings.get(&req.recording_id)?;
                    let poster =
                        sx.recordings.poster(&req.recording_id).ok().map(|jpeg| {
                            format!("data:image/jpeg;base64,{}", STANDARD.encode(jpeg))
                        });
                    Ok(RecordingGetOutput { recording, poster })
                })
                .await
            }
        })
        .description(RECORDING_GET_DESC),
    );

    let sx = sessions.clone();
    iii.register_function(
        RECORDING_READ_ID,
        RegisterFunction::new_async(move |req: RecordingReadInput| {
            let sx = sx.clone();
            async move {
                guard_recording(&sx, &Asking::now(), &req.recording_id).await?;
                on_disk(move || {
                    let length = req.length.unwrap_or(MAX_READ_BYTES).min(MAX_READ_BYTES);
                    let (bytes, size, mime) = if req.poster {
                        let still = sx.recordings.poster(&req.recording_id)?;
                        let size = still.len() as u64;
                        let from = req.offset.min(size) as usize;
                        let to = req.offset.saturating_add(length).min(size) as usize;
                        (still[from..to].to_vec(), size, "image/jpeg")
                    } else {
                        let info = sx.recordings.finished(&req.recording_id)?;
                        let bytes = sx.recordings.read(&req.recording_id, req.offset, length)?;
                        (bytes, info.size_bytes, info.format.mime())
                    };
                    Ok(RecordingReadOutput {
                        data: STANDARD.encode(bytes),
                        size,
                        mime: mime.to_string(),
                    })
                })
                .await
            }
        })
        .description(RECORDING_READ_DESC),
    );

    let sx = sessions.clone();
    iii.register_function(
        RECORDING_DELETE_ID,
        RegisterFunction::new_async(move |req: RecordingDeleteInput| {
            let sx = sx.clone();
            async move {
                guard_recording(&sx, &Asking::now(), &req.recording_id).await?;
                let video_deleted =
                    on_disk(move || sx.recordings.delete(&req.recording_id)).await?;
                Ok::<_, Error>(RecordingDeleteOutput {
                    ok: true,
                    video_deleted,
                })
            }
        })
        .description(RECORDING_DELETE_DESC),
    );

    let sx = sessions.clone();
    iii.register_function(
        RECORDING_KEEP_ID,
        RegisterFunction::new_async(move |req: RecordingKeepInput| {
            let sx = sx.clone();
            async move {
                guard_recording(&sx, &Asking::now(), &req.recording_id).await?;
                let kept = keep::keep(
                    sx.iii.clone(),
                    sx.recordings.clone(),
                    req.recording_id,
                    req.bucket,
                    req.folder,
                )
                .await
                .map_err(handler_err)?;
                Ok::<_, Error>(RecordingKeepOutput {
                    ok: true,
                    bucket: kept.copy.bucket,
                    key: kept.copy.key,
                    uri: kept.copy.uri,
                    size_bytes: kept.size_bytes,
                })
            }
        })
        .description(RECORDING_KEEP_DESC),
    );
}
