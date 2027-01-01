//! The team's own emoji.

use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::file::decode;
use super::{DONE, Empty, add};
use crate::chat::Chat;
use crate::emoji::{self, EmojiGroup};
use crate::view::EmojiView;

#[derive(Debug, Serialize, JsonSchema)]
struct Emoji {
    /// By name. The picture of one is `chat-client::file::get` with its file and no message.
    emoji: Vec<EmojiView>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct AddInput {
    /// `ship_day` for `:ship_day:`: small letters, numbers, `_` and `-`, up to 32.
    name: String,
    /// Base64: a PNG, GIF, JPEG or WebP of up to 256 KB. A square one looks best.
    picture: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct NameInput {
    name: String,
}

#[derive(Debug, Serialize, JsonSchema)]
struct Every {
    /// In the order of a picker.
    groups: Vec<EmojiGroup>,
}

pub(super) fn register(chat: &Arc<Chat>) {
    add(
        chat,
        "chat-client::emoji::all",
        Some("List every emoji"),
        "Every emoji with the names that people know it by, for a picker. In a message `:name:` becomes the emoji. Those of the team are in `chat-client::emoji::list`.",
        async |_: Arc<Chat>, _: Empty| {
            Ok(Every {
                groups: emoji::every(),
            })
        },
    );
    add(
        chat,
        "chat-client::emoji::list",
        Some("List the team's emoji"),
        "The emoji that people of the team added, and who added each. A message or a reaction names one as `:name:`.",
        async |chat: Arc<Chat>, _: Empty| {
            let session = chat.session()?;
            let emoji = emoji::list(&session.core())?;
            Ok(Emoji { emoji })
        },
    );
    add(
        chat,
        "chat-client::emoji::add",
        Some("Add an emoji for the team"),
        "Add a small picture under a name, for everyone on the team. The team's server can see it.",
        async |chat: Arc<Chat>, input: AddInput| {
            let picture = decode(&input.picture)?;
            chat.session()?.add_emoji(&input.name, &picture).await?;
            Ok(DONE)
        },
    );
    add(
        chat,
        "chat-client::emoji::remove",
        Some("Take an emoji away"),
        "Take away an emoji that this person added; an admin takes away any. Messages that use it show its name.",
        async |chat: Arc<Chat>, input: NameInput| {
            chat.session()?.remove_emoji(&input.name).await?;
            Ok(DONE)
        },
    );
}
