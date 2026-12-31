//! Emoji: those that everybody has, by the names that people know them by, and those that the team added.
//!
//! The team's are small pictures, each under a name, in the channel that everyone is in. That channel is open, so the server can see them. A message says `:name:`: who has the picture shows it, and once it
//! was taken away the name stands there.

use std::collections::HashMap;
use std::sync::LazyLock;

use iii_chat_protocol::entry::{Content, FileRef, MAX_EMOJI, MAX_EMOJI_IMAGE, is_emoji_name};
use iii_chat_protocol::{ChatError, Res};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::core::Core;
use crate::keywords::outside_code;
use crate::pictures;
use crate::session::{Session, offline};
use crate::store::Item;
use crate::view::{EmojiView, FileView, person_ref};

/// A picture this large is no emoji. The page makes it small before it comes here.
const MAX_SIDE: u32 = 1024;

/// An emoji that everybody has.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct KnownEmoji {
    pub emoji: String,
    /// What stands between the colons, the usual name first: `thumbsup` for `:thumbsup:`.
    pub names: Vec<String>,
    /// What it is: "thumbs up".
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EmojiGroup {
    /// "Smileys", "People".
    pub name: String,
    pub emoji: Vec<KnownEmoji>,
}

/// Those of a later year are a box on many machines.
const NEWEST: emojis::UnicodeVersion = emojis::UnicodeVersion::new(15, 0);

fn group_name(group: emojis::Group) -> &'static str {
    use emojis::Group;
    match group {
        Group::SmileysAndEmotion => "Smileys",
        Group::PeopleAndBody => "People",
        Group::AnimalsAndNature => "Nature",
        Group::FoodAndDrink => "Food",
        Group::TravelAndPlaces => "Travel",
        Group::Activities => "Activities",
        Group::Objects => "Objects",
        Group::Symbols => "Symbols",
        Group::Flags => "Flags",
    }
}

/// `thinking face` as a name: `thinking_face`.
fn as_name(label: &str) -> String {
    let words = label.split(|c: char| !c.is_ascii_alphanumeric());
    let words: Vec<&str> = words.filter(|w| !w.is_empty()).collect();
    words.join("_").to_ascii_lowercase()
}

fn names(emoji: &emojis::Emoji) -> Vec<String> {
    let mut names: Vec<String> = emoji.shortcodes().map(str::to_owned).collect();
    let name = as_name(emoji.name());
    if !names.contains(&name) {
        names.push(name);
    }
    names
}

/// All that a picker shows, in its order.
pub fn every() -> Vec<EmojiGroup> {
    let mut groups: Vec<EmojiGroup> = Vec::new();
    for emoji in emojis::iter().filter(|e| e.unicode_version() <= NEWEST) {
        let name = group_name(emoji.group());
        if groups.last().is_none_or(|group| group.name != name) {
            groups.push(EmojiGroup {
                name: name.to_owned(),
                emoji: Vec::new(),
            });
        }
        if let Some(group) = groups.last_mut() {
            group.emoji.push(KnownEmoji {
                emoji: emoji.as_str().to_owned(),
                names: names(emoji),
                label: emoji.name().to_owned(),
            });
        }
    }
    groups
}

/// The one that everybody has under this name.
pub fn named(name: &str) -> Option<&'static str> {
    static NAMES: LazyLock<HashMap<String, &'static str>> = LazyLock::new(|| {
        let mut all = HashMap::new();
        for emoji in emojis::iter() {
            for name in names(emoji) {
                all.entry(name).or_insert(emoji.as_str());
            }
        }
        all
    });
    let name = name.to_lowercase();
    // As Slack writes some of them: `man-shrugging`.
    let other = || NAMES.get(&name.replace('-', "_"));
    NAMES.get(&name).or_else(other).copied()
}

/// The names in a text as the emoji they mean, but not in code. `own`: those of the team, which stay as they are.
fn with_names(text: &str, own: impl Fn(&str) -> bool) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    // What stands before the first colon says whether a name can begin there: not in `10:30:15` or `a::b::c`.
    let mut free = true;
    while let Some(at) = rest.find(':') {
        let before = rest[..at].chars().next_back();
        let begins = before.map_or(free, |c| {
            c.is_whitespace() || matches!(c, '(' | '>' | '*' | '_' | '~')
        });
        out.push_str(&rest[..at]);
        let after = &rest[at + 1..];
        let end =
            after.find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '+' | '-')));
        let name = end.filter(|end| *end > 0 && after[*end..].starts_with(':'));
        let emoji = name
            .map(|end| &after[..end])
            .filter(|name| begins && !own(name));
        match (name, emoji.and_then(named)) {
            (Some(end), Some(emoji)) => {
                out.push_str(emoji);
                rest = &after[end + 1..];
                free = true;
            }
            _ => {
                out.push(':');
                rest = after;
                free = false;
            }
        }
    }
    out.push_str(rest);
    out
}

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
    /// What somebody wrote, with the emoji they named: `:tada:` is 🎉 whoever writes it, a person or a program.
    pub(crate) fn with_emoji(&self, text: &str) -> String {
        if !text.contains(':') {
            return text.to_owned();
        }
        let own = self.core().store.emoji().unwrap_or_default();
        let own = |name: &str| own.iter().any(|(known, ..)| known == name);
        outside_code(text, |part| with_names(part, own))
    }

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
        if let Some(usual) = named(name) {
            return Err(ChatError::new(
                "NAME_TAKEN",
                format!("Everybody has :{name}: already, it is {usual}. Take another name."),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_the_emoji_it_means() {
        let own = |name: &str| name == "ship_day";
        for (written, read) in [
            (":tada: out!", "🎉 out!"),
            (":white_check_mark: :100: (:x:)", "✅ 💯 (❌)"),
            (":+1::+1:", "👍👍"),
            (":-1: :man-shrugging:", "👎 🤷‍♂️"),
            (":thinking_face: and :thinking:", "🤔 and 🤔"),
            (":ship_day: at 10:30:15", ":ship_day: at 10:30:15"),
            (
                "std::vec::Vec, a:x:b, :nothing_like_it:",
                "std::vec::Vec, a:x:b, :nothing_like_it:",
            ),
            ("**:rocket:** ends with :", "**🚀** ends with :"),
        ] {
            assert_eq!(with_names(written, own), read);
        }
        let code = "`:x:` and\n```\n:x:\n```\n:x:";
        let read = outside_code(code, |part| with_names(part, own));
        assert_eq!(read, "`:x:` and\n```\n:x:\n```\n❌");
    }

    #[test]
    fn a_picker_has_them_all() {
        let groups = every();
        assert_eq!(groups.len(), 9);
        let all: Vec<&KnownEmoji> = groups.iter().flat_map(|g| &g.emoji).collect();
        assert!(all.len() > 1_500, "{}", all.len());
        assert!(
            all.iter()
                .all(|e| !e.names.is_empty() && !e.label.is_empty())
        );
        for wanted in ["🎧", "🎯", "🤔", "🚌"] {
            assert!(all.iter().any(|e| e.emoji == wanted), "{wanted}");
        }
    }
}
