//! The bytes of pictures and pages, in parts, as the iii app asks for them
//! (`media.file`).

use std::sync::Arc;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::looks::as_media;
use super::{Book, FILE};
use crate::error::{Res, bad, codes, refuse};
use crate::folder::MAX_FILE;
use crate::page::version::Source;
use crate::page::{MAX_CHARS, kind};
use crate::pictures::Screen;
use crate::worker::Worker;

/// Bytes in one answer: what the iii app asks for at most.
const PART: u64 = 786_432;

/// Exactly what a `payload` of this worker's answers has, and which part.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FileRequest {
    pub canvas_id: String,
    /// A screen as it was at one moment.
    #[serde(default)]
    pub version: Option<String>,
    /// Pixels: its picture that wide. Missing: the page whole, or the picture
    /// a still screen is.
    #[serde(default)]
    pub width: Option<u32>,
    /// A file canvas::export made.
    #[serde(default)]
    pub export: Option<String>,
    #[serde(default)]
    pub offset: u64,
    /// 786432 at most.
    #[serde(default)]
    pub length: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct FileResponse {
    /// base64.
    pub data: String,
    /// Bytes in the whole file.
    pub size: u64,
    pub mime: String,
}

async fn bytes(worker: &Arc<Worker>, ask: &FileRequest) -> Res<(Vec<u8>, &'static str)> {
    let version = match (&ask.version, &ask.export) {
        (Some(version), None) => version.clone(),
        (None, Some(export)) => {
            let export = export.clone();
            let read = move |canvas: &mut crate::folder::Canvas| canvas.exported(&export);
            return Ok((worker.look(&ask.canvas_id, read).await?, "application/zip"));
        }
        _ => return Err(bad("say which file: `version` or `export`")),
    };
    let (id, version, still) = worker
        .look(&ask.canvas_id, move |canvas| {
            let id = canvas.full_version(&version)?;
            let version = canvas.version(&id)?;
            let still = match &version.source {
                Source::Picture(sha) => Some(canvas.bytes(sha)?),
                Source::Page(_) => None,
            };
            Ok((id, version, still))
        })
        .await?;
    if let Some(still) = still {
        let mime = kind::mime("", &still);
        return Ok((still, mime));
    }
    if let Some(width) = ask.width {
        let screen = Screen {
            canvas_id: ask.canvas_id.clone(),
            version_id: id,
            version,
        };
        let shot = worker.pictures.shot(&worker.store, &screen, width);
        let bytes = shot.await?;
        if bytes.len() as u64 > MAX_FILE {
            return Err(refuse(codes::TOO_BIG, "this picture is over 8 MB"));
        }
        return Ok((bytes, "image/png"));
    }
    let whole = worker
        .look(&ask.canvas_id, move |canvas| canvas.whole(&version))
        .await?;
    if whole.chars > MAX_CHARS {
        return Err(refuse(
            codes::TOO_BIG,
            "with its files in it, this page is too heavy to be shown",
        ));
    }
    Ok((whole.html.into_bytes(), "text/html"))
}

async fn file(worker: Arc<Worker>, ask: FileRequest) -> Res<FileResponse> {
    let (bytes, mime) = bytes(&worker, &ask).await.map_err(as_media)?;
    let size = bytes.len() as u64;
    let from = ask.offset.min(size);
    let to = from
        .saturating_add(ask.length.unwrap_or(PART).min(PART))
        .min(size);
    let part = usize::try_from(from).ok().zip(usize::try_from(to).ok());
    let part = part
        .and_then(|(from, to)| bytes.get(from..to))
        .unwrap_or_default();
    Ok(FileResponse {
        data: STANDARD.encode(part),
        size,
        mime: mime.to_string(),
    })
}

pub fn write_down(book: &mut impl Book) {
    book.function(
        FILE,
        "Get a screen's picture or page",
        "The bytes of a screen's picture at a width, of its page whole, or of an export, in parts of at most 786432. \
         The iii app calls it with the payloads the other answers carry; to see a screen there is canvas::look.",
        file,
    );
}
