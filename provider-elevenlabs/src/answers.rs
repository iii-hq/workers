//! Reading what the service answers: never more than an answer may hold, and
//! never the key back. An address that somebody typed wrong, or a gateway in
//! between, may send anything.

use iii_sdk::errors::Error;
use serde::de::DeserializeOwned;

use crate::errors::upstream_status;

/// A list of voices or of models.
pub(crate) const MOST_LIST_BYTES: usize = 16 * 1024 * 1024;
/// The words of a recording, each with its times.
pub(crate) const MOST_TRANSCRIPT_BYTES: usize = 64 * 1024 * 1024;
/// The engine carries 64 MiB a message, and sound grows by a third in base64:
/// 25 minutes as WAV, 51 as their default MP3. More was paid for in vain.
pub(crate) const MOST_SOUND_BYTES: usize = 47 * 1024 * 1024;
/// A refusal says it in a few lines.
const MOST_REFUSAL_BYTES: usize = 64 * 1024;
/// The part of somebody else's words that goes into an error.
const MOST_SAID_CHARS: usize = 300;

/// What came, `most` bytes of it at most, and whether that is all.
pub(crate) async fn up_to(
    mut response: reqwest::Response,
    most: usize,
) -> Result<(Vec<u8>, bool), reqwest::Error> {
    let mut read = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        let room = most - read.len();
        if chunk.len() > room {
            read.extend_from_slice(&chunk[..room]);
            return Ok((read, false));
        }
        read.extend_from_slice(&chunk);
    }
    Ok((read, true))
}

/// Somebody else's words, for an error: without the key, and not many.
pub(crate) fn said(text: &str, credential: &str) -> String {
    let text = match credential {
        "" => text.to_string(),
        key => text.replace(key, "[key]"),
    };
    text.chars().take(MOST_SAID_CHARS).collect()
}

/// The body of an answer that went well; a refusal is its error.
pub(crate) async fn body(
    response: reqwest::Response,
    most: usize,
    credential: &str,
) -> Result<Vec<u8>, Error> {
    let status = response.status().as_u16();
    if !(200..300).contains(&status) {
        return Err(refused(response, credential).await);
    }
    let (body, whole) = up_to(response, most).await.map_err(|e| {
        let e = e.without_url().to_string();
        Error::Handler(format!("provider/bad_response: {}", said(&e, credential)))
    })?;
    if !whole {
        return Err(Error::Handler(format!(
            "provider/bad_response: the answer is larger than {most} bytes"
        )));
    }
    Ok(body)
}

/// What a refusal says.
pub(crate) async fn refusal_text(response: reqwest::Response) -> String {
    let read = up_to(response, MOST_REFUSAL_BYTES).await;
    let (body, _) = read.unwrap_or_default();
    String::from_utf8_lossy(&body).into_owned()
}

pub(crate) async fn refused(response: reqwest::Response, credential: &str) -> Error {
    let status = response.status().as_u16();
    upstream_status(status, &refusal_text(response).await, credential)
}

pub(crate) async fn json<T: DeserializeOwned>(
    response: reqwest::Response,
    most: usize,
    credential: &str,
) -> Result<T, Error> {
    let body = body(response, most, credential).await?;
    serde_json::from_slice(&body).map_err(|e| {
        // It may quote the value it did not expect.
        let e = said(&e.to_string(), credential);
        Error::Handler(format!("provider/bad_response: {e}"))
    })
}

/// A web page or an error in JSON, where sound was asked for.
pub(crate) fn is_text(response: &reqwest::Response) -> bool {
    response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|mime| mime.to_str().ok())
        .map(|mime| mime.trim_start().to_ascii_lowercase())
        .is_some_and(|mime| mime.starts_with("text/") || mime.starts_with("application/json"))
}

/// MP3: a tag, or the first frame.
pub(crate) fn is_mp3(sound: &[u8]) -> bool {
    sound.starts_with(b"ID3") || matches!(sound, [0xff, second, _, _, ..] if second & 0xe6 == 0xe2)
}
