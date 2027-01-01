//! A conversation: the operations that make it, and the key of a private one.
//!
//! Who is in a conversation is worked out from its signed operations, on the
//! server and on each client alike. A client seals keys only to the members it
//! worked out itself, so a server that names one more member gets nothing.

use std::collections::BTreeSet;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::chain::Chain;
use crate::entry::{Body, Entry};
use crate::keys::{DataKey, MachineKeys, SealKeys, seal};
use crate::{ChatError, PROTOCOL, Res, Signed, hash};

pub const KEY_DOMAIN: &str = "chat/conversation-key/v1";
pub const MAX_DIRECT: usize = 9;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// A channel the whole team can read and join. Not encrypted.
    Open,
    /// A channel only its members can read. Encrypted, and so are its name and its topic: [`unnamed`].
    Private,
    /// A message between people, fixed members. Encrypted.
    Direct,
}

impl Kind {
    pub fn sealed(self) -> bool {
        self != Kind::Open
    }
}

/// What changes a conversation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Op {
    Create {
        kind: Kind,
        #[serde(default)]
        name: String,
        #[serde(default)]
        topic: String,
        /// Everyone in it at the start, the creator included.
        members: Vec<String>,
        /// The channel every person joins on arrival.
        #[serde(default)]
        main: bool,
        /// Makes the id of a channel, with all of the above: [`channel_id`].
        #[serde(default, skip_serializing_if = "String::is_empty")]
        salt: String,
    },
    Rename {
        name: String,
    },
    Topic {
        topic: String,
    },
    Add {
        people: Vec<String>,
    },
    Remove {
        person: String,
    },
    Join,
    Leave,
    Archive,
    Restore,
    /// A change that a newer version made and this one can not read. It is never written.
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Conversation {
    pub id: String,
    pub kind: Kind,
    pub name: String,
    pub topic: String,
    pub members: BTreeSet<String>,
    /// Who was a member at any time.
    pub ever: BTreeSet<String>,
    pub main: bool,
    pub archived: bool,
    pub created_by: String,
    pub created_at: i64,
    /// The hash of the last change: what the next one names.
    pub last: String,
    /// A change was made to it that this version can not read ([`Conversation::pass_over`]): who is in it may be others
    /// than it says here, so nothing is written to it until a newer version read it again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub newer: bool,
}

/// A change by somebody who had not seen the last one.
pub const CHANGED_MEANWHILE: &str = "CHANGED_MEANWHILE";

fn refused(message: &str) -> ChatError {
    ChatError::new("NOT_ALLOWED", message)
}

fn short(parts: &[&[u8]]) -> String {
    hash(parts)
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(24)
        .collect()
}

/// The same people always make the same conversation.
pub fn direct_id<'a>(members: impl IntoIterator<Item = &'a str>) -> String {
    let members: BTreeSet<&str> = members.into_iter().collect();
    let mut parts: Vec<&[u8]> = vec![b"chat/direct/v1"];
    parts.extend(members.iter().map(|m| m.as_bytes()));
    format!("d_{}", short(&parts))
}

/// A channel's id says who created it and how, so that nobody can show another creation for it.
pub fn channel_id(by: &str, create: &Op) -> Res<String> {
    let Op::Create {
        kind,
        name,
        topic,
        members,
        main,
        salt,
    } = create
    else {
        return Err(ChatError::invalid(
            "a conversation begins with its creation",
        ));
    };
    if salt.len() < 16 {
        return Err(ChatError::invalid("this channel is not well made"));
    }
    let members: BTreeSet<&str> = members.iter().map(String::as_str).collect();
    let kind: &[u8] = if kind.sealed() { b"private" } else { b"open" };
    let main: &[u8] = if *main { b"main" } else { b"" };
    let mut parts: Vec<&[u8]> = vec![
        b"chat/channel/v1",
        by.as_bytes(),
        kind,
        name.as_bytes(),
        topic.as_bytes(),
        main,
        salt.as_bytes(),
    ];
    parts.extend(members.iter().map(|m| m.as_bytes()));
    Ok(format!("c_{}", short(&parts)))
}

/// What a private channel is called in what its server keeps, which says nothing of it. What its people call it is
/// encrypted, as a [`crate::entry::Content::Called`].
pub fn unnamed(salt: &str) -> String {
    let digest = hash(&[b"chat/unnamed/v1", salt.as_bytes()]);
    let digits = digest.bytes().take(16).map(|byte| byte & 15);
    digits.fold(UNNAMED.to_owned(), |name, digit| format!("{name}{digit:x}"))
}

const UNNAMED: &str = "private-";

/// Whether a name is one that [`unnamed`] makes.
pub fn is_unnamed(name: &str) -> bool {
    let digits = name.strip_prefix(UNNAMED);
    digits
        .is_some_and(|d| d.len() == 16 && d.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
}

/// A channel's name as it is kept: no `#`, no capitals, `-` for spaces.
pub fn channel_name(text: &str) -> Res<String> {
    let mut name = String::new();
    for c in text.trim().trim_start_matches('#').to_lowercase().chars() {
        if c.is_alphanumeric() || c == '_' {
            name.push(c);
        } else if (c.is_whitespace() || matches!(c, '-' | '.' | '/' | '&'))
            && !name.is_empty()
            && !name.ends_with('-')
        {
            name.push('-');
        }
    }
    let name = name.trim_end_matches('-').to_owned();
    if name.is_empty() || name.chars().count() > 60 {
        return Err(ChatError::invalid(
            "A channel name has 1 to 60 letters or numbers.",
        ));
    }
    Ok(name)
}

pub(crate) fn topic_ok(topic: &str) -> Res<()> {
    if topic.chars().count() > 250 {
        return Err(ChatError::invalid("A topic has at most 250 characters."));
    }
    Ok(())
}

impl Conversation {
    pub fn create(id: &str, by: &str, at: i64, op: &Op) -> Res<Self> {
        let Op::Create {
            kind,
            name,
            topic,
            members,
            main,
            salt,
        } = op
        else {
            return Err(ChatError::invalid(
                "a conversation begins with its creation",
            ));
        };
        let members: BTreeSet<String> = members.iter().cloned().collect();
        if !members.contains(by) {
            return Err(refused("Who creates a conversation is in it."));
        }
        topic_ok(topic)?;
        if *kind == Kind::Direct {
            if members.len() > MAX_DIRECT {
                return Err(ChatError::invalid(
                    "A direct message has at most 9 people. Create a private channel instead.",
                ));
            }
            if id != direct_id(members.iter().map(String::as_str))
                || !name.is_empty()
                || !topic.is_empty()
                || *main
                || !salt.is_empty()
            {
                return Err(ChatError::untrusted("this direct message is not well made"));
            }
        } else {
            if id != channel_id(by, op)? || channel_name(name)? != *name {
                return Err(ChatError::invalid("this channel is not well made"));
            }
            if *main && *kind != Kind::Open {
                return Err(ChatError::invalid("the channel everyone joins is open"));
            }
        }
        Ok(Self {
            id: id.to_owned(),
            kind: *kind,
            name: name.clone(),
            topic: topic.clone(),
            ever: members.clone(),
            members,
            main: *main,
            archived: false,
            created_by: by.to_owned(),
            created_at: at,
            last: String::new(),
            newer: false,
        })
    }

    /// The conversation after a change that somebody signed. The server and every client work it out here, so what one
    /// takes the others take.
    pub fn follow(before: Option<&Self>, entry: &Entry, signed: &Signed) -> Res<Self> {
        let Body::Op { change, after } = &entry.body else {
            return Err(ChatError::invalid("this is not a change"));
        };
        let mut next = match before {
            None => {
                if after.is_some() {
                    return Err(ChatError::untrusted(
                        "a conversation begins with its creation",
                    ));
                }
                Self::create(&entry.conversation, &entry.person, entry.at, change)?
            }
            Some(before) => {
                before.comes_next(after.as_ref())?;
                let mut next = before.clone();
                next.apply(&entry.person, change)?;
                next
            }
        };
        next.last = hash(&[signed.payload.as_bytes()]);
        Ok(next)
    }

    /// Who is in a private channel must be the same for everybody, so its changes have one order.
    fn comes_next(&self, after: Option<&String>) -> Res<()> {
        if self.kind.sealed() && after != Some(&self.last) {
            return Err(ChatError::new(
                CHANGED_MEANWHILE,
                "Somebody changed this channel meanwhile. Try again.",
            ));
        }
        Ok(())
    }

    /// The conversation after a change that a client can not read: the next one names it all the same, and nothing is
    /// written here any more. A server never does this: it takes no change it can not check.
    pub fn pass_over(&self, entry: &Entry, signed: &Signed) -> Res<Self> {
        let Body::Op { after, .. } = &entry.body else {
            return Err(ChatError::invalid("this is not a change"));
        };
        self.comes_next(after.as_ref())?;
        Ok(Self {
            last: hash(&[signed.payload.as_bytes()]),
            newer: true,
            ..self.clone()
        })
    }

    /// Whether `person` may do `op`, and the conversation after it.
    pub fn apply(&mut self, by: &str, op: &Op) -> Res<()> {
        if *op == Op::Unknown {
            return Err(ChatError::new(
                "OTHER_VERSION",
                "A newer version of the chat made this change. Update the chat here.",
            ));
        }
        let member = self.members.contains(by);
        if self.archived && *op != Op::Restore {
            return Err(refused("This channel is archived."));
        }
        if self.kind == Kind::Direct {
            return Err(refused("The people of a direct message do not change."));
        }
        if !member && !(self.kind == Kind::Open && matches!(op, Op::Join | Op::Restore)) {
            return Err(refused("Only members can do this."));
        }
        match op {
            Op::Create { .. } => return Err(ChatError::invalid("it exists already")),
            Op::Unknown => unreachable!("refused above"),
            Op::Rename { name } => {
                if channel_name(name)? != *name {
                    return Err(ChatError::invalid("this is not a channel name"));
                }
                self.name = name.clone();
            }
            Op::Topic { topic } => {
                topic_ok(topic)?;
                self.topic = topic.clone();
            }
            Op::Add { people } => {
                if people.is_empty() {
                    return Err(ChatError::invalid("nobody to add"));
                }
                for person in people {
                    self.members.insert(person.clone());
                    self.ever.insert(person.clone());
                }
            }
            Op::Remove { person } => {
                if self.main {
                    return Err(refused("Everyone is in this channel."));
                }
                if person == by {
                    return Err(ChatError::invalid("leave the channel instead"));
                }
                if !self.members.remove(person) {
                    return Err(ChatError::invalid("this person is not in the channel"));
                }
            }
            Op::Join => {
                self.members.insert(by.to_owned());
                self.ever.insert(by.to_owned());
            }
            Op::Leave => {
                if self.main {
                    return Err(refused("Everyone is in this channel. Mute it instead."));
                }
                self.members.remove(by);
            }
            Op::Archive => {
                if self.main {
                    return Err(refused("The channel everyone is in can not be archived."));
                }
                self.archived = true;
            }
            Op::Restore => self.archived = false,
        }
        Ok(())
    }

    /// Whether its people's name for it is not known here: it did not come yet, or has no key.
    pub fn is_unnamed(&self) -> bool {
        self.kind == Kind::Private && is_unnamed(&self.name)
    }

    /// What a server takes of a private channel: nothing that tells what it is about. Channels of before have their
    /// name in what was signed then, so this is asked of what is new, and not in [`Conversation::follow`].
    pub fn tells_nothing(&self, op: &Op) -> Res<()> {
        let told = match op {
            Op::Create {
                kind: Kind::Private,
                name,
                topic,
                salt,
                ..
            } => *name != unnamed(salt) || !topic.is_empty(),
            Op::Rename { .. } | Op::Topic { .. } => self.kind == Kind::Private,
            _ => false,
        };
        if told {
            return Err(ChatError::new(
                "OTHER_VERSION",
                "The name of a private channel is encrypted now. Update the chat on this machine.",
            ));
        }
        Ok(())
    }

    pub fn may_read(&self, person: &str) -> bool {
        self.kind == Kind::Open || self.members.contains(person)
    }
}

/// A conversation's key, sealed to one member.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Grant {
    pub person: String,
    /// Which of the person's sets of machines, and which of its keys.
    pub genesis: String,
    pub key_epoch: u32,
    pub sealed: String,
}

/// The key of one epoch of a conversation, for some of its members, signed by the member who gives it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct KeyBatch {
    pub v: u32,
    pub conversation: String,
    pub epoch: u32,
    /// Says which key it is: every batch of an epoch has the same.
    pub mark: String,
    /// How far who made the key had read the conversation: whoever was taken out after that may have it.
    pub after: u64,
    pub person: String,
    pub machine: String,
    pub at: i64,
    pub grants: Vec<Grant>,
}

fn grant_context(conversation: &str, epoch: u32, person: &str, genesis: &str, key: u32) -> String {
    format!("chat/conversation-key/v1|{conversation}|{epoch}|{person}|{genesis}|{key}")
}

/// The key of an epoch, as who has it gives it on.
#[derive(Clone, Copy)]
pub struct EpochKey<'a> {
    pub epoch: u32,
    pub key: &'a DataKey,
    /// [`KeyBatch::after`].
    pub after: u64,
}

impl KeyBatch {
    pub fn make<'a>(
        keys: &MachineKeys,
        person: &str,
        conversation: &str,
        EpochKey { epoch, key, after }: EpochKey<'_>,
        to: impl IntoIterator<Item = &'a Chain>,
        at: i64,
    ) -> Res<Signed> {
        let grants = to
            .into_iter()
            .map(|chain| {
                let current = chain.key();
                let context = grant_context(
                    conversation,
                    epoch,
                    &chain.person,
                    &chain.genesis,
                    current.epoch,
                );
                Ok(Grant {
                    person: chain.person.clone(),
                    genesis: chain.genesis.clone(),
                    key_epoch: current.epoch,
                    sealed: seal(&current.public, &context, key.as_bytes())?,
                })
            })
            .collect::<Res<Vec<_>>>()?;
        let batch = KeyBatch {
            v: PROTOCOL,
            conversation: conversation.to_owned(),
            epoch,
            mark: key.mark(),
            after,
            person: person.to_owned(),
            machine: keys.id(),
            at,
            grants,
        };
        Signed::make(keys, KEY_DOMAIN, &batch)
    }

    /// The key, when one of the grants is for this secret. `None`: no grant for it here.
    pub fn open(
        &self,
        person: &str,
        genesis: &str,
        epoch: u32,
        secret: &SealKeys,
    ) -> Res<Option<DataKey>> {
        let Some(grant) = self
            .grants
            .iter()
            .find(|g| g.person == person && g.genesis == genesis && g.key_epoch == epoch)
        else {
            return Ok(None);
        };
        let context = grant_context(&self.conversation, self.epoch, person, genesis, epoch);
        let key = DataKey::from_slice(&secret.open(&grant.sealed, &context)?)?;
        if key.mark() != self.mark {
            return Err(ChatError::untrusted("the grant holds another key"));
        }
        Ok(Some(key))
    }
}
