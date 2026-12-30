//! What a conversation is made of: signed entries, numbered by the server.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::conversation::{Kind, Op};
use crate::keys::{DataKey, MachineKeys};
use crate::{ChatError, PROTOCOL, Res, Signed, b64, check_id, unb64};

pub const ENTRY_DOMAIN: &str = "chat/entry/v1";
/// The most a message may have, in characters.
pub const MAX_TEXT: usize = 12_000;
/// The most a signed entry may weigh.
pub const MAX_ENTRY: usize = 128 * 1024;
pub const MAX_FILES: usize = 10;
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Content {
    Text {
        text: String,
        /// The message this one answers, when it is in a thread.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        thread: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        files: Vec<FileRef>,
        /// The people named with `@`.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        mentions: Vec<String>,
        /// Written by the person's agent, not by the person.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        agent: bool,
    },
    Edit {
        target: String,
        text: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        mentions: Vec<String>,
    },
    React {
        target: String,
        emoji: String,
        on: bool,
    },
}

impl Content {
    /// Ids name rows and files: one that is not an id could name another file of the person's.
    fn check_ids(&self) -> Res<()> {
        match self {
            Content::Text { thread, files, .. } => {
                let files = files.iter().map(|f| &f.id);
                thread.iter().chain(files).try_for_each(|id| check_id(id))
            }
            Content::Edit { target, .. } | Content::React { target, .. } => check_id(target),
        }
    }

    pub fn check(&self) -> Res<()> {
        self.check_ids()?;
        let long = |text: &str| text.chars().count() > MAX_TEXT;
        match self {
            Content::Text { text, files, .. } => {
                if text.trim().is_empty() && files.is_empty() {
                    return Err(ChatError::invalid("Write something first."));
                }
                if files.len() > MAX_FILES {
                    return Err(ChatError::invalid("A message has at most 10 files."));
                }
                if long(text) {
                    return Err(ChatError::invalid(
                        "This message is too long. Send it as a file.",
                    ));
                }
            }
            Content::Edit { text, .. } => {
                if text.trim().is_empty() {
                    return Err(ChatError::invalid(
                        "Write something, or delete the message.",
                    ));
                }
                if long(text) {
                    return Err(ChatError::invalid(
                        "This message is too long. Send it as a file.",
                    ));
                }
            }
            Content::React { emoji, .. } => {
                if emoji.is_empty()
                    || emoji.chars().count() > 16
                    || emoji.contains(char::is_whitespace)
                {
                    return Err(ChatError::invalid("A reaction is one emoji."));
                }
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "is", rename_all = "snake_case")]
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
        serde_json::from_slice(&plain).map_err(|e| ChatError::invalid(e.to_string()))
    }
}

/// What ties a chunk of a file to its place in it.
pub fn file_context(id: &str, index: u32, total: u32) -> String {
    format!("chat/file/v1|{id}|{index}|{total}")
}
