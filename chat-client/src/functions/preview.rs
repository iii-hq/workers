//! What a page behind a link says of itself.

use std::sync::Arc;

use iii_chat_protocol::ChatError;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::add;
use crate::chat::Chat;

#[derive(Debug, Deserialize, JsonSchema)]
struct LinkInput {
    /// `https://` or `http://`.
    url: String,
}

#[derive(Debug, Serialize, JsonSchema)]
struct Said {
    title: String,
    /// A line or two about it; may be empty.
    text: String,
    /// The host of the link.
    site: String,
}

#[derive(Debug, Serialize, JsonSchema)]
struct Found {
    /// Null when the page says nothing, takes too long, or is one that is left alone: not of the web, or one whose
    /// address may be a secret. Also when the person wants no previews.
    page: Option<Said>,
}

pub(super) fn register(chat: &Arc<Chat>) {
    add(
        chat,
        "chat-client::preview::get",
        None,
        "Internal: the title of the page a link leads to, read by this machine, for a name to begin with.",
        async |chat: Arc<Chat>, input: LinkInput| {
            let session = chat.session()?;
            session.need_ready()?;
            if input.url.len() > iii_chat_protocol::entry::MAX_URL {
                return Err(ChatError::invalid("This link is too long."));
            }
            let page = session.look_at(input.url.trim()).await;
            Ok(Found {
                page: page.map(|page| Said {
                    title: page.title,
                    text: page.text,
                    site: page.site,
                }),
            })
        },
    );
}
