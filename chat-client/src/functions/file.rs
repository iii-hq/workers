//! Files.

use std::sync::Arc;

use iii_chat_protocol::{ChatError, Res};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{Empty, IdInput, add, conversation, missing};
use crate::chat::Chat;
use crate::view::FileView;

#[derive(Debug, Deserialize, JsonSchema)]
struct FileInput {
    conversation: String,
    name: String,
    #[serde(default)]
    mime: String,
    /// Of a picture, so that its place is kept while it loads.
    #[serde(default)]
    width: Option<u32>,
    #[serde(default)]
    height: Option<u32>,
    /// Base64: the whole file, or its next part.
    data: String,
    /// A uuid that joins the parts of one file, sent in order.
    #[serde(default)]
    upload: Option<String>,
    /// Where this part begins in the file. With it a part may be sent again when its answer did not come: it is taken
    /// once.
    #[serde(default)]
    offset: Option<u64>,
    /// More parts follow.
    #[serde(default)]
    more: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
struct Added {
    /// Pass its id to `chat-client::message::send`. None until the last part.
    file: Option<FileView>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct GetFileInput {
    /// The message it is in. Left out for the picture of an emoji of the team.
    #[serde(default)]
    message: String,
    file: String,
    /// A file comes in parts of 1 MB, from 0.
    #[serde(default)]
    part: u32,
}

#[derive(Debug, Serialize, JsonSchema)]
struct FilePart {
    file: FileView,
    /// Base64.
    data: String,
    part: u32,
    parts: u32,
}

const PART: usize = 1024 * 1024;

/// How the iii app asks for a file: any part, in any order.
#[derive(Debug, Deserialize, JsonSchema)]
struct BytesInput {
    /// Left out for the picture of an emoji of the team.
    #[serde(default)]
    message: String,
    file: String,
    #[serde(default)]
    offset: usize,
    #[serde(default)]
    length: Option<usize>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct Bytes {
    /// Base64.
    data: String,
    /// Of the whole file.
    size: usize,
    mime: String,
}

const BYTES: usize = 768 * 1024;

pub(super) fn decode(data: &str) -> Res<Vec<u8>> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(|_| ChatError::invalid("data is base64"))
}

async fn add_file(chat: Arc<Chat>, input: FileInput) -> Res<Added> {
    let session = chat.session()?;
    let id = conversation(&session, &input.conversation, true).await?;
    let part = decode(&input.data)?;
    let max = chat.max_file_bytes();
    let put = async |data: &[u8]| -> Res<FileView> {
        let mime = match input.mime.trim() {
            "" => "application/octet-stream",
            mime => mime,
        };
        let size = input.width.zip(input.height);
        let file = session.put_file(&id, &input.name, mime, size, data, max);
        Ok((&file.await?).into())
    };
    let Some(name) = &input.upload else {
        let file = Some(put(&part).await?);
        return Ok(Added { file });
    };
    let upload = chat.uploads.of(name);
    let mut upload = upload.lock().await;
    if upload.added.is_none() {
        upload.take(&part, input.offset, max)?;
        if input.more {
            return Ok(Added { file: None });
        }
        match put(&upload.data).await {
            Ok(file) => {
                upload.data = Vec::new();
                upload.added = Some(file);
            }
            Err(error) => {
                // Without a place its last part can not come again.
                if input.offset.is_none() {
                    chat.uploads.forget(name);
                }
                return Err(error);
            }
        }
    }
    Ok(Added {
        file: upload.added.clone(),
    })
}

async fn get_file(chat: Arc<Chat>, input: GetFileInput) -> Res<FilePart> {
    use base64::Engine;
    let session = chat.session()?;
    let (file, data) = session.get_file(&input.message, &input.file).await?;
    let parts = data.len().div_ceil(PART).max(1) as u32;
    let part = data
        .chunks(PART)
        .nth(input.part as usize)
        .ok_or_else(|| missing("such part of the file"))?;
    Ok(FilePart {
        file: (&file).into(),
        data: base64::engine::general_purpose::STANDARD.encode(part),
        part: input.part,
        parts,
    })
}

/// The bytes from `offset` on, at most `length` and never more than the iii app takes at once.
fn slice(data: &[u8], offset: usize, length: Option<usize>) -> &[u8] {
    let rest = data.get(offset..).unwrap_or_default();
    &rest[..rest.len().min(length.unwrap_or(BYTES)).min(BYTES)]
}

async fn file_bytes(chat: Arc<Chat>, input: BytesInput) -> Res<Bytes> {
    use base64::Engine;
    let session = chat.session()?;
    let (file, data) = session.get_file(&input.message, &input.file).await?;
    let part = slice(&data, input.offset, input.length);
    Ok(Bytes {
        data: base64::engine::general_purpose::STANDARD.encode(part),
        size: data.len(),
        mime: file.mime,
    })
}

pub(super) fn register(chat: &Arc<Chat>) {
    add(
        chat,
        "chat-client::file::add",
        Some("Add a file"),
        "Give a file to a conversation, encrypted when it is private. `chat-client::message::send` with its id shows it there. A file over 1 MB is sent in parts with one `upload` id.",
        add_file,
    );
    add(
        chat,
        "chat-client::file::drop",
        Some("Take back a file"),
        "Take away a file that was added and not sent, by its id, here and on the team's server. One that a message has is refused with the code `FILE_IN_USE`: delete the message. One that is not known is no error.",
        async |chat: Arc<Chat>, input: IdInput| {
            chat.session()?.drop_file(&input.id).await?;
            Ok(Empty {})
        },
    );
    add(
        chat,
        "chat-client::file::get",
        Some("Open a file"),
        "The content of a file somebody sent, in parts of 1 MB.",
        get_file,
    );
    add(
        chat,
        "chat-client::file::part",
        None,
        "Internal: bytes of a file somebody sent, for the iii app to draw, share or save it.",
        file_bytes,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_given_from_any_place_and_never_too_much_at_once() {
        let data = vec![7; BYTES + 10];
        assert_eq!(slice(&data, 0, None).len(), BYTES);
        assert_eq!(slice(&data, BYTES, None).len(), 10);
        assert_eq!(slice(&data, 5, Some(3)).len(), 3);
        assert_eq!(slice(&data, 0, Some(usize::MAX)).len(), BYTES);
        assert!(slice(&data, BYTES + 11, Some(1)).is_empty());
    }
}
