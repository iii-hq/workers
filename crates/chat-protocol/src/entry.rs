//! What a conversation is made of: signed entries, numbered by the server.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::conversation::{Conversation, Kind, Op, channel_name, is_unnamed, topic_ok};
use crate::keys::{DataKey, MachineKeys};
use crate::parts::{Ask, Thing, Voice, part};
use crate::{ChatError, PROTOCOL, Res, Signed, b64, check_id, is_moment, unb64};

pub const ENTRY_DOMAIN: &str = "chat/entry/v1";
/// The most a message may have, in characters.
pub const MAX_TEXT: usize = 12_000;
/// The most a signed entry may weigh.
pub const MAX_ENTRY: usize = 128 * 1024;
pub const MAX_FILES: usize = 10;
pub const MAX_PREVIEWS: usize = 3;
pub const MAX_URL: usize = 2_048;
pub const MAX_TITLE: usize = 300;
pub const MAX_PREVIEW_TEXT: usize = 600;
pub const MAX_SITE: usize = 100;
pub const MAX_PREVIEW_IMAGE: u64 = 512 * 1024;
pub const MAX_APP_NAME: usize = 60;
pub const MAX_BOOKMARKS: usize = 20;
pub const MAX_BOOKMARK_TITLE: usize = 100;
pub const MAX_EMOJI_NAME: usize = 32;
pub const MAX_EMOJI_IMAGE: u64 = 256 * 1024;
/// How many emoji a team has.
pub const MAX_EMOJI: usize = 500;
pub const MAX_PERSONAL_KEY: usize = 200;
/// Bytes of the JSON of what a person keeps under one key: a draft of [`MAX_TEXT`] fits, whatever it is written in.
pub const MAX_PERSONAL: usize = 64 * 1024;
/// An open one is named where everybody reads it.
const ONLY_PRIVATE: &str = "Only what a private channel is called is encrypted.";
/// Bytes of a file in one call.
pub const FILE_CHUNK: usize = 384 * 1024;

/// A file of a message. In a private conversation its key travels here, inside what is encrypted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FileRef {
    pub id: String,
    pub name: String,
    pub mime: String,
    pub size: u64,
    /// Of the content before it is encrypted, base64url.
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
}

fn no(this: &bool) -> bool {
    !this
}

/// A message.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Text {
    pub text: String,
    /// The message this one answers, when it is in a thread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<FileRef>,
    /// The people named with `@`; `*` is everybody.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mentions: Vec<String>,
    /// Written by the person's agent, not by the person.
    #[serde(default, skip_serializing_if = "no")]
    pub agent: bool,
    // What follows is newer than the first release, whose readers show the message without it: `text` alone says what
    // the message says.
    /// An answer in a thread that is shown in the conversation, too.
    #[serde(default, skip_serializing_if = "no")]
    pub also: bool,
    /// What the person does (`/me waves`), not what they say.
    #[serde(default, skip_serializing_if = "no")]
    pub me: bool,
    /// Names whoever is active when it comes (`@here`), and nobody else.
    #[serde(default, skip_serializing_if = "no")]
    pub here: bool,
    /// What is behind its links, looked up by the machine that sent it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub previews: Vec<Preview>,
    /// The message it passes on, whose words are in `text`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forward: Option<Forward>,
    /// The program that posted it for the person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<App>,
    // What these three say stands at the end of `text` as well: [`crate::parts`].
    /// A question that is answered by pressing.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "part"
    )]
    pub ask: Option<Ask>,
    /// At most 5 cards of other workers, as they were when it was sent.
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "part"
    )]
    pub things: Vec<Thing>,
    /// One of `files` is what the person said.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "part"
    )]
    pub voice: Option<Voice>,
}

/// What a page behind a link says of itself.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Preview {
    pub url: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub site: String,
    /// A file like any other of the conversation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<FileRef>,
}

/// Where a message that is passed on was written.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Forward {
    /// Empty when it is a private one and some who read this may not be in it: the id of a direct message tells who is
    /// in it to whoever tries the names. Who has the original finds it by `message`.
    pub conversation: String,
    pub message: String,
    pub person: String,
    pub at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct App {
    pub name: String,
    /// One emoji.
    pub icon: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Bookmark {
    pub title: String,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
// Most of what is read is a message, and it is read one at a time: a box would save nothing.
#[allow(clippy::large_enum_variant)]
pub enum Content {
    Text(Text),
    Edit {
        target: String,
        text: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        mentions: Vec<String>,
        /// Those of the message from now on. None leaves them as they are.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        previews: Option<Vec<Preview>>,
    },
    React {
        target: String,
        emoji: String,
        on: bool,
    },
    // The kinds from here on are newer than the first release: [`Content::is_new`].
    /// A message everybody in the conversation finds again; the last one by number counts.
    Pin {
        target: String,
        on: bool,
    },
    /// The links over a conversation: the whole list, of which the last one by number counts.
    Bookmarks {
        items: Vec<Bookmark>,
    },
    /// A picture the team uses as an emoji, or, without a file, one it does not use any more. Only in the channel
    /// everyone is in.
    Emoji {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        file: Option<FileRef>,
    },
    /// Something a person keeps for themselves, for all of their machines. Only in the conversation they have with
    /// themselves, which is encrypted. None takes it away.
    Personal {
        key: String,
        value: Option<Value>,
    },
    /// What a private channel is called, or what it is for: the last one by number counts, of each. With both it is
    /// what the channel begins with, which counts only where nobody said another before. Only there, where the server
    /// is not to know it.
    Called {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        topic: Option<String>,
    },
    /// What a newer version wrote and this one can not read. It is never written: who keeps it keeps the signed text.
    #[serde(other)]
    Unknown,
}

/// A line that is shown where nothing says who chose its words: no line breaks, and nothing that writes backwards.
pub(crate) fn is_line(text: &str, most: usize) -> bool {
    text.chars().count() <= most && !text.chars().any(hides)
}

pub(crate) fn hides(c: char) -> bool {
    c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// `text` as such a line, for words that come from elsewhere.
pub fn line(text: &str, most: usize) -> String {
    let words = text.split(|c: char| c.is_whitespace() || c.is_control());
    let words: Vec<&str> = words.filter(|word| !word.is_empty()).collect();
    let line: String = words
        .join(" ")
        .chars()
        .filter(|c| !hides(*c))
        .take(most)
        .collect();
    line.trim_end().to_owned()
}

pub(crate) fn is_emoji(text: &str) -> bool {
    !text.is_empty() && text.chars().count() <= 16 && !text.contains(char::is_whitespace)
}

/// The name of an emoji of the team, without the colons.
pub fn is_emoji_name(name: &str) -> bool {
    (1..=MAX_EMOJI_NAME).contains(&name.len())
        && name
            .bytes()
            .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-'))
}

/// `:name:`, in a reaction.
pub(crate) fn is_named_emoji(text: &str) -> bool {
    let name = text.strip_prefix(':').and_then(|t| t.strip_suffix(':'));
    name.is_some_and(is_emoji_name)
}

pub(crate) fn is_link(url: &str, schemes: &[&str]) -> bool {
    let scheme = url.split_once("://").map(|(scheme, _)| scheme);
    scheme.is_some_and(|s| schemes.iter().any(|known| s.eq_ignore_ascii_case(known)))
        && is_line(url, MAX_URL)
        && !url.contains(char::is_whitespace)
}

fn check_picture(file: &FileRef, most: u64) -> Res<()> {
    check_id(&file.id)?;
    if !file.mime.starts_with("image/") {
        return Err(ChatError::invalid("This is not a picture."));
    }
    if file.size > most {
        return Err(ChatError::invalid(format!(
            "This picture is too large. It has at most {} KB.",
            most / 1024
        )));
    }
    Ok(())
}

impl Preview {
    pub fn check(&self) -> Res<()> {
        let fits = is_link(&self.url, &["http", "https"])
            && is_line(&self.title, MAX_TITLE)
            && is_line(&self.text, MAX_PREVIEW_TEXT)
            && is_line(&self.site, MAX_SITE);
        if !fits {
            return Err(ChatError::invalid("this preview is not well made"));
        }
        self.image
            .iter()
            .try_for_each(|image| check_picture(image, MAX_PREVIEW_IMAGE))
    }
}

fn check_previews(previews: &[Preview]) -> Res<()> {
    if previews.len() > MAX_PREVIEWS {
        return Err(ChatError::invalid("a message has at most 3 previews"));
    }
    previews.iter().try_for_each(Preview::check)
}

impl Forward {
    pub fn check(&self) -> Res<()> {
        check_id(&self.message)?;
        let fits = is_line(&self.conversation, 64) && is_line(&self.person, 200);
        if !fits || !is_moment(self.at) {
            return Err(ChatError::invalid("this message is not well passed on"));
        }
        Ok(())
    }
}

impl App {
    pub fn check(&self) -> Res<()> {
        if self.name.trim().is_empty() || !is_line(&self.name, MAX_APP_NAME) {
            return Err(ChatError::invalid(
                "The name of a program has 1 to 60 characters.",
            ));
        }
        if !is_emoji(&self.icon) || !is_line(&self.icon, 16) {
            return Err(ChatError::invalid("The icon of a program is one emoji."));
        }
        Ok(())
    }
}

impl Bookmark {
    pub fn check(&self) -> Res<()> {
        if self.title.trim().is_empty() || !is_line(&self.title, MAX_BOOKMARK_TITLE) {
            return Err(ChatError::invalid(
                "The name of a bookmark has 1 to 100 characters.",
            ));
        }
        if !is_link(&self.url, &["http", "https", "iii"]) {
            return Err(ChatError::invalid(
                "A bookmark is a link that begins with https://, http:// or iii://.",
            ));
        }
        Ok(())
    }
}

fn check_personal(key: &str, value: Option<&Value>) -> Res<()> {
    let plain =
        !key.is_empty() && is_line(key, MAX_PERSONAL_KEY) && !key.contains(char::is_whitespace);
    if !plain {
        return Err(ChatError::invalid("this is not a key of the person's own"));
    }
    let size = value.map_or(Ok(0), |v| serde_json::to_string(v).map(|v| v.len()));
    if size.is_ok_and(|size| size <= MAX_PERSONAL) {
        Ok(())
    } else {
        Err(ChatError::invalid("This is too long to be kept."))
    }
}

fn check_length(text: &str) -> Res<()> {
    if text.chars().count() > MAX_TEXT {
        return Err(ChatError::invalid(
            "This message is too long. Send it as a file.",
        ));
    }
    Ok(())
}

impl Text {
    pub fn check(&self) -> Res<()> {
        let files = self.files.iter().map(|f| &f.id);
        self.thread
            .iter()
            .chain(files)
            .try_for_each(|id| check_id(id))?;
        if self.text.trim().is_empty() && self.files.is_empty() {
            return Err(ChatError::invalid("Write something first."));
        }
        if self.files.len() > MAX_FILES {
            return Err(ChatError::invalid("A message has at most 10 files."));
        }
        check_length(&self.text)?;
        if self.also && self.thread.is_none() {
            return Err(ChatError::invalid(
                "only an answer in a thread is also shown in the conversation",
            ));
        }
        // `/me` is said of the person, and beside a program stands the name that the program chose.
        if self.me && self.app.is_some() {
            return Err(ChatError::invalid(
                "a program does not say what a person does",
            ));
        }
        check_previews(&self.previews)?;
        self.forward.iter().try_for_each(Forward::check)?;
        self.app.iter().try_for_each(App::check)?;
        self.check_parts()
    }
}

impl Content {
    pub fn read(plain: &str) -> Res<Self> {
        serde_json::from_str(plain).map_err(|e| ChatError::invalid(e.to_string()))
    }

    /// What a reader does before [`Content::check`]: [`Text::tidy`].
    pub fn tidy(&mut self) {
        if let Content::Text(text) = self {
            text.tidy();
        }
    }

    /// What everybody checks, who writes as who reads: a peer can send anything. What is not known here has nothing to
    /// check but its size and its signature, which are not looked at here.
    pub fn check(&self) -> Res<()> {
        match self {
            Content::Text(text) => text.check(),
            Content::Edit {
                target,
                text,
                previews,
                ..
            } => {
                // Ids name rows and files: one that is not an id could name another file of the person's.
                check_id(target)?;
                if text.trim().is_empty() {
                    return Err(ChatError::invalid(
                        "Write something, or delete the message.",
                    ));
                }
                check_length(text)?;
                check_previews(previews.as_deref().unwrap_or_default())
            }
            Content::React { target, emoji, .. } => {
                check_id(target)?;
                if !is_emoji(emoji) && !is_named_emoji(emoji) {
                    return Err(ChatError::invalid("A reaction is one emoji."));
                }
                Ok(())
            }
            Content::Pin { target, .. } => check_id(target),
            Content::Bookmarks { items } => {
                if items.len() > MAX_BOOKMARKS {
                    return Err(ChatError::invalid(
                        "A conversation has at most 20 bookmarks.",
                    ));
                }
                items.iter().try_for_each(Bookmark::check)
            }
            Content::Emoji { name, file } => {
                if !is_emoji_name(name) {
                    return Err(ChatError::invalid(
                        "The name of an emoji has up to 32 small letters without accents, numbers, _ or -.",
                    ));
                }
                file.iter()
                    .try_for_each(|file| check_picture(file, MAX_EMOJI_IMAGE))
            }
            Content::Personal { key, value } => check_personal(key, value.as_ref()),
            Content::Called { name, topic } => {
                if let Some(name) = name
                    && channel_name(name)? != *name
                {
                    return Err(ChatError::invalid("this is not a channel name"));
                }
                // It says that the name is not known.
                if name.as_deref().is_some_and(is_unnamed) {
                    return Err(ChatError::invalid("Choose another name."));
                }
                topic.iter().try_for_each(|topic| topic_ok(topic))
            }
            Content::Unknown => Ok(()),
        }
    }

    /// Whether it may stand in this conversation.
    pub fn fits(&self, conversation: &Conversation) -> Res<()> {
        let alone = conversation.kind == Kind::Direct && conversation.members.len() == 1;
        match self {
            Content::Emoji { .. } if !conversation.main => Err(ChatError::invalid(
                "The team's emoji are in the channel everyone is in.",
            )),
            Content::Personal { .. } if !alone => Err(ChatError::invalid(
                "What a person keeps for themselves goes to nobody else.",
            )),
            Content::Called { .. } if conversation.kind != Kind::Private => {
                Err(ChatError::invalid(ONLY_PRIVATE))
            }
            _ => Ok(()),
        }
    }

    /// Whether a server of the first release refuses it in an open channel, where it reads what it keeps. A later one
    /// keeps every kind and says so: [`crate::api::UNKNOWN`].
    pub fn is_new(&self) -> bool {
        match self {
            Content::Text(_) | Content::Edit { .. } => false,
            Content::React { emoji, .. } => !is_emoji(emoji),
            _ => true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "is", rename_all = "snake_case")]
// As in [`Content`].
#[allow(clippy::large_enum_variant)]
pub enum Body {
    /// Changes the conversation. In a private one `after` is the hash of the change before it, so that no change can be
    /// repeated, left out or put elsewhere without everybody noticing.
    Op {
        change: Op,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<String>,
    },
    /// Content of an open channel.
    Open { content: Content },
    /// Content of a private channel or a direct message, encrypted with the conversation's key of `epoch`.
    Sealed {
        epoch: u32,
        nonce: String,
        data: String,
    },
    /// Takes back a message of the same person: the server erases its content, that of its edits, and these files.
    Delete {
        target: String,
        #[serde(default)]
        edits: Vec<String>,
        #[serde(default)]
        files: Vec<String>,
    },
    /// As [`Content::Unknown`].
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Entry {
    pub v: u32,
    pub conversation: String,
    /// Chosen by who writes: sending it twice keeps one.
    pub id: String,
    pub person: String,
    pub machine: String,
    pub at: i64,
    pub body: Body,
}

/// Who writes an entry, and where.
#[derive(Debug, Clone, Copy)]
pub struct Author<'a> {
    pub keys: &'a MachineKeys,
    pub person: &'a str,
    pub conversation: &'a str,
    pub id: &'a str,
    pub at: i64,
}

impl Author<'_> {
    pub fn sign(&self, body: Body) -> Res<Signed> {
        let entry = Entry {
            v: PROTOCOL,
            conversation: self.conversation.to_owned(),
            id: self.id.to_owned(),
            person: self.person.to_owned(),
            machine: self.keys.id(),
            at: self.at,
            body,
        };
        let signed = Signed::make(self.keys, ENTRY_DOMAIN, &entry)?;
        if signed.payload.len() > MAX_ENTRY {
            return Err(ChatError::invalid(
                "This message is too long. Send it as a file.",
            ));
        }
        Ok(signed)
    }

    /// Content in the form its conversation takes: open, or encrypted with `key`.
    pub fn content(
        &self,
        kind: Kind,
        key: Option<(u32, &DataKey)>,
        content: &Content,
    ) -> Res<Signed> {
        content.check()?;
        match content {
            Content::Unknown => return Err(ChatError::invalid("this can not be written here")),
            Content::Personal { .. } if !kind.sealed() => {
                return Err(ChatError::invalid(
                    "What a person keeps for themselves is encrypted.",
                ));
            }
            Content::Called { .. } if kind != Kind::Private => {
                return Err(ChatError::invalid(ONLY_PRIVATE));
            }
            _ => {}
        }
        if !kind.sealed() {
            return self.sign(Body::Open {
                content: content.clone(),
            });
        }
        let (epoch, key) =
            key.ok_or_else(|| ChatError::invalid("a private conversation needs its key"))?;
        let plain = serde_json::to_vec(content).map_err(|e| ChatError::invalid(e.to_string()))?;
        let context = content_context(
            self.conversation,
            epoch,
            self.person,
            &self.keys.id(),
            self.id,
        );
        let (nonce, data) = key.encrypt(&context, &plain)?;
        self.sign(Body::Sealed {
            epoch,
            nonce: b64(&nonce),
            data: b64(&data),
        })
    }
}

fn content_context(
    conversation: &str,
    epoch: u32,
    person: &str,
    machine: &str,
    id: &str,
) -> String {
    format!("chat/content/v1|{conversation}|{epoch}|{person}|{machine}|{id}")
}

impl Entry {
    /// The entry of a signed text, checked against the machine's key.
    pub fn check(signed: &Signed, sign_key: &str) -> Res<Self> {
        signed.check(ENTRY_DOMAIN, sign_key)?;
        let entry: Entry = signed.read()?;
        if entry.v != PROTOCOL {
            return Err(ChatError::invalid("another version of the chat wrote this"));
        }
        check_id(&entry.id)?;
        Ok(entry)
    }

    /// What a sealed body holds.
    pub fn open(&self, key: &DataKey) -> Res<Content> {
        Content::read(&self.unseal(key)?)
    }

    /// The same as the text it was, for who keeps what it can not read.
    pub fn unseal(&self, key: &DataKey) -> Res<String> {
        let Body::Sealed { epoch, nonce, data } = &self.body else {
            return Err(ChatError::invalid("this entry is not encrypted"));
        };
        let context = content_context(
            &self.conversation,
            *epoch,
            &self.person,
            &self.machine,
            &self.id,
        );
        let plain = key.decrypt(&context, &unb64(nonce)?, &unb64(data)?)?;
        String::from_utf8(plain).map_err(|e| ChatError::invalid(e.to_string()))
    }
}

/// What ties a chunk of a file to its place in it.
pub fn file_context(id: &str, index: u32, total: u32) -> String {
    format!("chat/file/v1|{id}|{index}|{total}")
}
