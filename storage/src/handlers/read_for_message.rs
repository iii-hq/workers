//! `storage::readForMessage`: a file in parts, as the iii app asks for what a
//! message of the Chat draws (`native-ui/`): `{data, size, mime}` for an
//! `offset` and a `length` (docs/sops/native-ui.md, "Files and sound").
//! Internal: anybody else has getObject and thumbnail.

use super::{AppState, err_to_str, get_object, thumbnail};
use crate::error::StorageError;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The most bytes one part has: what the app asks for at a time.
const PART: u64 = 768 * 1024;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ReadReq {
    pub bucket: String,
    pub key: String,
    /// The version the message is about: another one is SOURCE_CHANGED, so
    /// that a picture kept by its etag is always that one.
    pub etag: Option<String>,
    /// A light copy of a picture, 320, 640 or 1280 px on its longest side;
    /// without it, the file itself.
    pub edge: Option<u32>,
    #[serde(default)]
    pub offset: u64,
    pub length: Option<u64>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ReadResp {
    /// Base64 of at most `length` bytes from `offset`.
    pub data: String,
    /// The whole file's, in bytes.
    pub size: u64,
    pub mime: String,
}

pub async fn handle(state: &AppState, req: ReadReq) -> Result<ReadResp, String> {
    let length = req.length.unwrap_or(PART).min(PART);
    let (etag, answer) = if let Some(edge) = req.edge {
        let copy = thumbnail::handle(
            state,
            thumbnail::ThumbnailReq {
                bucket: req.bucket.clone(),
                key: req.key.clone(),
                edge,
            },
        )
        .await?;
        let bytes = B64
            .decode(&copy.body_base64)
            .map_err(|e| format!("the thumbnail isn't base64: {e}"))?;
        let from = usize::try_from(req.offset).map_or(bytes.len(), |o| o.min(bytes.len()));
        let to = bytes.len().min(from + length as usize);
        let part = ReadResp {
            data: B64.encode(&bytes[from..to]),
            size: bytes.len() as u64,
            mime: copy.content_type,
        };
        (copy.etag, part)
    } else {
        let read = get_object::handle(
            state,
            get_object::GetReq {
                bucket: req.bucket.clone(),
                key: req.key.clone(),
                version_id: None,
                offset: Some(req.offset),
                length: Some(length),
            },
        )
        .await?;
        let part = ReadResp {
            data: read.body_base64,
            size: read.size,
            mime: mime(read.content_type, &req.key),
        };
        (read.etag, part)
    };
    if req.etag.is_some_and(|asked| bare(&asked) != bare(&etag)) {
        return Err(err_to_str(StorageError::SourceChanged {
            bucket: req.bucket,
            key: req.key,
        }));
    }
    Ok(answer)
}

/// An etag as every provider's calls agree on it: some answer it in quotes.
fn bare(etag: &str) -> &str {
    etag.trim_start_matches("W/").trim_matches('"')
}

/// What the object says it is; a video put without saying so goes by its name, or no player would take it.
fn mime(said: String, key: &str) -> String {
    if !matches!(
        said.as_str(),
        "" | "application/octet-stream" | "binary/octet-stream"
    ) {
        return said;
    }
    let ending = key.rsplit('.').next().unwrap_or_default();
    match ending.to_ascii_lowercase().as_str() {
        "mp4" | "m4v" => "video/mp4".into(),
        "mov" => "video/quicktime".into(),
        "webm" => "video/webm".into(),
        _ => said,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::mock::MockBackend;
    use crate::backend::{Backend, GetResp as BackendGetResp};
    use chrono::Utc;
    use serde_json::json;
    use std::collections::HashMap;
    use std::sync::Arc;

    async fn read(
        body: &[u8],
        size: u64,
        kind: &str,
        req: serde_json::Value,
    ) -> Result<ReadResp, String> {
        let backend = Arc::new(MockBackend::default());
        backend.responses.lock().unwrap().get = Some(Ok(BackendGetResp {
            body: body.to_vec(),
            content_type: kind.into(),
            etag: "\"e1\"".into(),
            last_modified: Utc::now(),
            size,
            offset: 0,
            headers: None,
        }));
        let buckets = HashMap::from([("shop".to_string(), backend as Arc<dyn Backend>)]);
        handle(
            &AppState::new(buckets),
            serde_json::from_value(req).unwrap(),
        )
        .await
    }

    #[tokio::test]
    async fn a_part_says_what_the_app_needs_of_it() {
        let asked =
            json!({"bucket": "shop", "key": "a.mp4", "etag": "e1", "offset": 2, "length": 3});
        let part = read(b"01abc5678", 9, "video/mp4", asked).await.unwrap();
        assert_eq!(B64.decode(&part.data).unwrap(), b"abc");
        assert_eq!((part.size, part.mime.as_str()), (9, "video/mp4"));
    }

    #[tokio::test]
    async fn another_version_is_not_the_one_the_message_is_about() {
        let asked = json!({"bucket": "shop", "key": "a.mp4", "etag": "\"e0\""});
        let err = read(b"abc", 3, "video/mp4", asked).await.unwrap_err();
        assert!(err.contains("SOURCE_CHANGED"), "{err}");
        // Without a version, whatever is there.
        let asked = json!({"bucket": "shop", "key": "a.mp4"});
        assert!(read(b"abc", 3, "video/mp4", asked).await.is_ok());
    }

    #[test]
    fn a_video_put_without_a_type_goes_by_its_name() {
        let mime = |said: &str, key: &str| super::mime(said.into(), key);
        assert_eq!(mime("application/octet-stream", "a/B.MP4"), "video/mp4");
        assert_eq!(mime("application/octet-stream", "a.webm"), "video/webm");
        assert_eq!(
            mime("application/octet-stream", "a.bin"),
            "application/octet-stream"
        );
        assert_eq!(mime("video/quicktime", "a.mp4"), "video/quicktime");
    }

    #[test]
    fn etags_are_the_same_in_quotes_or_out_of_them() {
        assert_eq!(bare("\"abc\""), bare("abc"));
        assert_eq!(bare("W/\"abc\""), "abc");
    }
}
