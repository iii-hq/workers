//! The emoji that the team added: small pictures, each under a name, in the channel that everyone is in.
//!
//! That channel is open, so the server can see them. A message says `:name:`: who has the picture shows it, and once it
//! was taken away the name stands there.

use iii_chat_protocol::entry::{Content, FileRef, MAX_EMOJI, MAX_EMOJI_IMAGE, is_emoji_name};
use iii_chat_protocol::{ChatError, Res};

use crate::core::Core;
use crate::pictures;
use crate::session::{Session, offline};
use crate::store::Item;
use crate::view::{EmojiView, FileView, person_ref};

/// A picture this large is no emoji. The page makes it small before it comes here.
const MAX_SIDE: u32 = 1024;

/// The team's emoji as somebody sees them, by name.
pub fn list(core: &Core) -> Res<Vec<EmojiView>> {
    let admin = core.team.iter().any(|m| m.name == core.me && m.admin);
    let all = core.store.emoji()?.into_iter();
    Ok(all
        .map(|(name, file, person)| EmojiView {
            name,
            file: FileView::from(&file),
            mine: person == core.me,
            can_remove: admin || person == core.me,
            person: person_ref(core, &person),
        })
        .collect())
}

impl Session {
    fn main_channel(&self) -> Res<String> {
        let talks = self.core().store.talks()?;
        talks
            .into_iter()
            .filter_map(|t| t.conversation)
            .find(|c| c.main)
            .map(|c| c.id)
            .ok_or_else(offline)
    }

    pub async fn add_emoji(&self, name: &str, picture: &[u8]) -> Res<()> {
        let name = name.trim().trim_matches(':');
        if !is_emoji_name(name) {
            return Err(ChatError::invalid(
                "A name has small letters, numbers, _ and -, up to 32 of them.",
            ));
        }
        if picture.len() as u64 > MAX_EMOJI_IMAGE {
            return Err(ChatError::invalid(format!(
                "The picture of an emoji has at most {} KB.",
                MAX_EMOJI_IMAGE / 1024
            )));
        }
        let (mime, width, height) = pictures::look(picture)
            .filter(|(_, width, height)| *width.max(height) <= MAX_SIDE)
            .ok_or_else(|| {
                ChatError::invalid("Take a PNG, GIF, JPEG or WebP picture that is not too large.")
            })?;
        let have = self.core().store.emoji()?;
        if have.iter().any(|(other, ..)| other == name) {
            return Err(ChatError::new(
                "NAME_TAKEN",
                format!("There is an emoji :{name}: already."),
            ));
        }
        if have.len() >= MAX_EMOJI {
            return Err(ChatError::new(
                "TOO_MANY",
                format!("The team has {MAX_EMOJI} emoji already. Take one away first."),
            ));
        }
        let main = self.main_channel()?;
        let size = Some((width, height));
        let file = self
            .put_file(&main, name, mime, size, picture, MAX_EMOJI_IMAGE)
            .await?;
        let emoji = Content::Emoji {
            name: name.to_owned(),
            file: Some(file.clone()),
        };
        let added = self.now_or_not(&main, emoji).await;
        self.core().store.drop_upload(&file.id)?;
        added
    }

    /// Takes one away. The messages that use it say its name from then on.
    pub async fn remove_emoji(&self, name: &str) -> Res<()> {
        let name = name.trim().trim_matches(':').to_owned();
        let known = list(&self.core())?.into_iter().find(|e| e.name == name);
        let known = known.ok_or_else(|| {
            ChatError::new("NOT_FOUND", format!("There is no emoji :{name}: here."))
        })?;
        if !known.can_remove {
            return Err(ChatError::new(
                "NOT_ALLOWED",
                "Only who added an emoji, or an admin, takes it away.",
            ));
        }
        let main = self.main_channel()?;
        let emoji = Content::Emoji { name, file: None };
        self.now_or_not(&main, emoji).await
    }

    /// The picture of one, by the id of its file.
    pub async fn emoji_file(&self, file: &str) -> Res<(FileRef, Vec<u8>)> {
        let found = self.core().store.emoji()?;
        let found = found.into_iter().find(|(_, f, _)| f.id == file);
        let (_, file, _) =
            found.ok_or_else(|| ChatError::new("NOT_FOUND", "This emoji was taken away."))?;
        let data = self.fetch(&self.main_channel()?, &file).await?;
        Ok((file, data))
    }

    /// Sends what makes no sense later: when it can not go now or is refused, nothing of it stays here.
    pub(crate) async fn now_or_not(&self, conversation: &str, content: Content) -> Res<()> {
        let id = self.queue(conversation, Item::Content { content })?;
        let sent = self.send_waiting().await;
        let waits = self.core().store.outbox()?.into_iter();
        let Some(left) = waits.into_iter().find(|out| out.id == id) else {
            return Ok(());
        };
        self.core().store.sent(&id)?;
        Err(match left.error {
            Some(reason) => ChatError::new("REFUSED", reason),
            None => sent.err().unwrap_or_else(offline),
        })
    }
}
