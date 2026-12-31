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

use super::turn::Call;
use super::{get_session, guard_closed, handler_err};
use crate::person::Asking;
use crate::recorder::encoder::Format;
use crate::recorder::keep;
use crate::recorder::library::{MAX_READ_BYTES, RecordingInfo, not_found};
use crate::recorder::moments::Moment;
use crate::recorder::starter::StartedBy;
use crate::session::Sessions;

pub const RECORDING_START_ID: &str = "browser::recording::start";
pub const RECORDING_START_DESC: &str = "Record a tab's page to a video (mp4, or webm), in real time, whether or not anybody \
     watches it. Without `path` the worker keeps the video until somebody decides about it \
     (browser::recording::list, read, keep, delete). Pictures only, no sound; a tab resized \
     meanwhile is fitted into the first size. Where a click or a tap lands is drawn into the \
     video, never into the page, but for what a person presses while an agent records. Needs \
     ffmpeg: browser::doctor says beforehand (`recording_available`).";
pub const RECORDING_STOP_ID: &str = "browser::recording::stop";
pub const RECORDING_STOP_DESC: &str = "Stop a tab's recording, wait for its video, and return it: id, absolute path, length and \
     pictures in the file. An error when there is no whole video, with ffmpeg's own words and \
     what was kept of it. A recording that ended because its tab closed is returned too, by the \
     first stop after that, and one that you began and a person or another agent stopped by your \
     own stop. Stopping when nothing is recording returns ok=false.";
pub const RECORDING_LIST_ID: &str = "browser::recording::list";
pub const RECORDING_LIST_DESC: &str = "The recordings the worker knows, newest first, the one being recorded included with its \
     length so far. `session_id` keeps one tab's.";
pub const RECORDING_GET_ID: &str = "browser::recording::get";
pub const RECORDING_GET_DESC: &str = "One recording by its id, with its still as a data URI when it has one, and `moments`: what \
     was done on the page and when in the video, an agent's steps and, when a person recorded \
     it, their presses.";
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
    /// Who began it, as the worker knows them.
    pub started_by: Option<StartedBy>,
    /// Where the page is pressed is drawn into the film for a moment: by a person only
    /// in a recording that a person began.
    pub taps_drawn: bool,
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
    /// What was done on the page while it was filmed, in the order of the film: the
    /// steps of agents and, in a recording that a person began, that they pressed. At
    /// most 200.
    pub moments: Vec<Moment>,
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
fn guard_recording(sessions: &Sessions, for_others: bool, id: &str) -> Result<(), Error> {
    let visible = |r: &RecordingInfo| r.recording_id == id && !sessions.recording_closed(r);
    if for_others && !sessions.recordings.any(visible) {
        return Err(handler_err(not_found(id)));
    }
    Ok(())
}

pub fn register(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    iii.register_function(
        RECORDING_START_ID,
        RegisterFunction::new_async(move |call: Call<RecordingStartInput>| {
            let sx = sx.clone();
            async move {
                let by = Asking::now();
                let mut caller = call.caller(|_| None);
                let (_, req) = call.open();
                let for_others = by.is_for_others(&sx.iii).await;
                caller.person &= !for_others;
                let session = get_session(&sx, &req.session_id).await?;
                let started = sx
                    .start_recording(
                        &session,
                        req.format.as_deref(),
                        req.path.as_deref(),
                        req.requested_by,
                        &sx.starter(&caller, &req.session_id),
                    )
                    .await;
                if let Err(refused) = guard_closed(&sx, &by, &session.id).await {
                    if let Ok(info) = &started {
                        sx.end_recording(&session, Some(&info.recording_id)).await;
                    }
                    return Err(refused);
                }
                let info = started.map_err(handler_err)?;
                if for_others && sx.recording_closed(&info) {
                    sx.end_recording(&session, Some(&info.recording_id)).await;
                    return Err(handler_err("agents may not use this browser profile"));
                }
                Ok::<_, Error>(RecordingStartOutput {
                    ok: true,
                    recording_id: info.recording_id,
                    path: info.path,
                    format: info.format,
                    width: info.width,
                    height: info.height,
                    started_by: info.started_by,
                    taps_drawn: info.taps_drawn,
                })
            }
        })
        .description(RECORDING_START_DESC),
    );

    let sx = sessions.clone();
    iii.register_function(
        RECORDING_STOP_ID,
        RegisterFunction::new_async(move |call: Call<RecordingStopInput>| {
            let sx = sx.clone();
            async move {
                let asking = Asking::now();
                let mut caller = call.caller(|_| None);
                let (_, req) = call.open();
                let for_others = asking.is_for_others(&sx.iii).await;
                caller.person &= !for_others;
                guard_closed(&sx, &asking, &req.session_id).await?;
                let by = sx.starter(&caller, &req.session_id);
                let hidden = || for_others && sx.recordings_closed(&req.session_id);
                let stopped = if hidden() {
                    None
                } else {
                    sx.stop_recording(&req.session_id, &by).await
                };
                let mut info = if hidden() {
                    None
                } else {
                    stopped.transpose().map_err(handler_err)?
                };
                let visible = |r: &RecordingInfo| !for_others || !sx.recording_closed(r);
                info = info.filter(visible);
                sx.name_starters(info.as_mut_slice()).await;
                let info = info.filter(visible);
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
                let sessions = sx.clone();
                let mut recordings = on_disk(move || {
                    Ok(sessions
                        .recordings
                        .list_where(req.session_id.as_deref(), |r| {
                            !for_others || !sessions.recording_closed(r)
                        }))
                })
                .await?;
                let visible = |r: &RecordingInfo| !for_others || !sx.recording_closed(r);
                recordings.retain(visible);
                sx.name_starters(&mut recordings).await;
                recordings.retain(visible);
                let total_bytes = recordings
                    .iter()
                    .filter(|info| info.in_worker && !info.missing)
                    .map(|info| info.size_bytes)
                    .sum();
                Ok::<_, Error>(RecordingListOutput {
                    recordings,
                    total_bytes,
                })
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
                let for_others = Asking::now().is_for_others(&sx.iii).await;
                let id = req.recording_id;
                let guard = || guard_recording(&sx, for_others, &id);
                guard()?;
                let library = sx.recordings.clone();
                let read = id.clone();
                let found = on_disk(move || {
                    let recording = library.get(&read)?;
                    let poster = library
                        .poster(&read)
                        .ok()
                        .map(|jpeg| format!("data:image/jpeg;base64,{}", STANDARD.encode(jpeg)));
                    Ok((recording, poster))
                })
                .await;
                guard()?;
                let (mut recording, poster) = found?;
                sx.name_starters(std::slice::from_mut(&mut recording)).await;
                guard()?;
                // A clear while looking up the starter removes the moments too.
                let moments = sx.recordings.moments(&id);
                guard()?;
                Ok::<_, Error>(RecordingGetOutput {
                    recording,
                    poster,
                    moments,
                })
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
                let for_others = Asking::now().is_for_others(&sx.iii).await;
                let id = req.recording_id.clone();
                guard_recording(&sx, for_others, &id)?;
                let library = sx.recordings.clone();
                let read = on_disk(move || {
                    let length = req.length.unwrap_or(MAX_READ_BYTES).min(MAX_READ_BYTES);
                    let (bytes, size, mime) = if req.poster {
                        let still = library.poster(&req.recording_id)?;
                        let size = still.len() as u64;
                        let from = req.offset.min(size) as usize;
                        let to = req.offset.saturating_add(length).min(size) as usize;
                        (still[from..to].to_vec(), size, "image/jpeg")
                    } else {
                        let info = library.finished(&req.recording_id)?;
                        let bytes = library.read(&req.recording_id, req.offset, length)?;
                        (bytes, info.size_bytes, info.format.mime())
                    };
                    Ok(RecordingReadOutput {
                        data: STANDARD.encode(bytes),
                        size,
                        mime: mime.to_string(),
                    })
                })
                .await;
                guard_recording(&sx, for_others, &id)?;
                read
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
                let for_others = Asking::now().is_for_others(&sx.iii).await;
                let video_deleted = on_disk(move || {
                    if for_others
                        && sx
                            .recordings
                            .any(|r| r.recording_id == req.recording_id && sx.recording_closed(r))
                    {
                        return Err(not_found(&req.recording_id));
                    }
                    sx.recordings.delete(&req.recording_id)
                })
                .await?;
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
                let for_others = Asking::now().is_for_others(&sx.iii).await;
                let id = req.recording_id.clone();
                guard_recording(&sx, for_others, &id)?;
                let sessions = sx.clone();
                let kept = keep::keep_if(
                    sx.iii.clone(),
                    sx.recordings.clone(),
                    req.recording_id,
                    req.bucket,
                    req.folder,
                    move |info| !for_others || !sessions.recording_closed(info),
                )
                .await;
                guard_recording(&sx, for_others, &id)?;
                let kept = kept.map_err(handler_err)?;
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
