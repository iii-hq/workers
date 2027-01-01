//! The server's door, and what goes through it.
//!
//! A member's machine reaches two functions: [`HELLO`] says who it is, with a
//! token of the `identity` worker and a proof that it holds a machine's key,
//! and [`CALL`] runs one of the functions below for it. The server knows the
//! caller by the connection, which the engine names, so no request says who
//! makes it.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::chain::PersonBox;
use crate::keys::{Machine, MachineKeys};
use crate::people::About;
use crate::{ChatError, PROTOCOL, Res, Signed};

pub const HELLO: &str = "chat-server::team::hello";
/// [`HELLO`] of who works at the server's own machine, without a token. It is no function for members, so none of them
/// can take the host's place.
pub const HOST_HELLO: &str = "chat-server::host::hello";
pub const CALL: &str = "chat-server::team::call";

/// These need no machine in the chat yet: a new one uses them to come in.
pub const PERSON_GET: &str = "chat-server::person::get";
pub const PERSON_CREATE: &str = "chat-server::person::create";
pub const MACHINE_ASK: &str = "chat-server::machine::ask";

pub const PERSON_EXTEND: &str = "chat-server::person::extend";
pub const MACHINE_DISMISS: &str = "chat-server::machine::dismiss";
pub const MACHINE_LEAVE: &str = "chat-server::machine::leave";
pub const STATE: &str = "chat-server::state";
pub const ENTRIES: &str = "chat-server::entry::list";
pub const APPEND: &str = "chat-server::entry::append";
pub const KEYS_ADD: &str = "chat-server::key::add";
pub const READ: &str = "chat-server::read::mark";
pub const MUTE: &str = "chat-server::mute::set";
pub const TYPING: &str = "chat-server::typing";
pub const FILE_PUT: &str = "chat-server::file::put";
pub const FILE_GET: &str = "chat-server::file::get";
pub const FILE_DROP: &str = "chat-server::file::drop";
/// These a server has that says [`PEOPLE`].
pub const PRESENCE_SET: &str = "chat-server::presence::set";
pub const PRESENCE_GET: &str = "chat-server::presence::get";
pub const PERSON_SET_STATUS: &str = "chat-server::person::set-status";
pub const PERSON_SET_PROFILE: &str = "chat-server::person::set-profile";

pub const PROOF_DOMAIN: &str = "chat/hello/v1";
pub const ASK_DOMAIN: &str = "chat/machine-ask/v1";
pub const LEAVE_DOMAIN: &str = "chat/machine-leave/v1";
/// How long a new machine's request waits.
pub const ASK_TTL_MS: i64 = 60 * 60 * 1000;
/// How far a machine's clock may be from the server's.
pub const CLOCK_SLACK_MS: i64 = 10 * 60 * 1000;
/// A client says hello at least this often; the server forgets one that did not for three times as long.
pub const HELLO_EVERY_SECS: u64 = 10;

/// Said in [`Hello::features`] and [`Welcome::features`]: a content of a kind that is not known is kept word for word, to
/// be read by who knows it.
pub const UNKNOWN: &str = "unknown";
/// Said there by who tells, or hears, who is active and what people say of themselves.
pub const PEOPLE: &str = "people";

/// The function a client registers for the server's events. Built from the id a client gives, never taken from it.
pub fn sink(client: &str) -> Option<String> {
    let hex: String = client.chars().filter(|c| *c != '-').collect();
    (hex.len() == 32 && hex.chars().all(|c| c.is_ascii_hexdigit()))
        .then(|| format!("chat-client-{}::on-event", hex.to_ascii_lowercase()))
}

/// What an rbac-proxy puts before the functions a member's machine registers, so that none of them can take the place
/// of another worker's. `machine` is the one `identity::verify` answers.
pub fn member_prefix(machine: &str) -> String {
    format!("member-{machine}")
}

/// Signed by a machine of the chat for one connection ([`PROOF_DOMAIN`]).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Proof {
    pub client: String,
    pub machine: String,
    pub at: i64,
}

impl Proof {
    pub fn make(keys: &MachineKeys, client: &str, at: i64) -> Res<Signed> {
        Signed::make(
            keys,
            PROOF_DOMAIN,
            &Proof {
                client: client.to_owned(),
                machine: keys.id(),
                at,
            },
        )
    }

    /// The machine a proof is of, for this connection and now.
    pub fn check(
        signed: &Signed,
        client: &str,
        now: i64,
        key_of: impl FnOnce(&str) -> Option<String>,
    ) -> Res<String> {
        let proof: Proof = signed.read()?;
        let key = key_of(&proof.machine).ok_or_else(|| {
            ChatError::new("MACHINE_NOT_IN_USE", "This machine is not in the chat.")
        })?;
        signed.check(PROOF_DOMAIN, &key)?;
        if proof.client != client {
            return Err(ChatError::untrusted("this proof is of another connection"));
        }
        if (now - proof.at).abs() > CLOCK_SLACK_MS {
            return Err(ChatError::new(
                "CLOCK_OFF",
                "This machine's clock is more than 10 minutes off. Set it and try again.",
            ));
        }
        Ok(proof.machine)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Hello {
    /// From `identity::token`.
    pub token: String,
    /// A uuid of this connection; events are called on `chat-client-<uuid>::on-event`.
    pub client: String,
    /// The version of the format the client speaks.
    pub protocol: u32,
    /// The `function_registration_prefix` of this connection, when it comes through an rbac-proxy.
    #[serde(default)]
    pub prefix: Option<String>,
    /// None while the machine is not in the chat yet.
    #[serde(default)]
    pub proof: Option<Signed>,
    /// What this client does beyond the first release, such as [`UNKNOWN`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub features: Vec<String>,
}

impl Hello {
    pub fn new(
        token: String,
        client: String,
        prefix: Option<String>,
        proof: Option<Signed>,
    ) -> Self {
        Self {
            token,
            client,
            protocol: PROTOCOL,
            prefix,
            proof,
            features: vec![UNKNOWN.into(), PEOPLE.into()],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Welcome {
    /// The caller's name on this server.
    pub name: String,
    pub protocol: u32,
    pub version: String,
    /// Another one after each start of the server, which then knows no connection and may have said things nobody heard.
    #[serde(default)]
    pub boot: String,
    /// The server's clock, milliseconds since 1970.
    pub now: i64,
    /// The machine of the proof, once it checked.
    pub machine: Option<String>,
    pub max_file_bytes: u64,
    /// What this server does beyond the first release, such as [`UNKNOWN`]. One of the first release says nothing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub features: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Call {
    /// One of the functions of `chat-server` a member may use.
    pub function_id: String,
    #[serde(default)]
    pub payload: Value,
}

/// What [`CALL`] answers.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Answer {
    /// What the function called answered.
    pub answer: Value,
}

/// A person of the team, as the `identity` worker has them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Member {
    pub name: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub avatar_url: Option<String>,
    /// False once they left the team; what they wrote stays.
    pub active: bool,
    #[serde(default)]
    pub admin: bool,
    /// When they joined the team. None for its host, who was there before anybody.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub joined_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PersonRecord {
    pub person: String,
    /// The person's chains, oldest first. The last is in use; an earlier one ended when the person started over.
    pub chains: Vec<Vec<Signed>>,
}

/// Asks for the caller's own record.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct PersonGet {
    /// Also give the boxes made for this machine.
    #[serde(default)]
    pub machine: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct PersonGetAnswer {
    /// None: this person is not in the chat yet.
    pub record: Option<PersonRecord>,
    pub boxes: Vec<PersonBox>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PersonCreate {
    /// The first link and the recovery code's confirmation.
    pub links: Vec<Signed>,
    pub boxes: Vec<PersonBox>,
    /// Replace the chain in use. Everybody is told that the person's key changed.
    #[serde(default)]
    pub start_over: bool,
}

/// A new machine that asks to be let in ([`ASK_DOMAIN`]), signed by itself.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Ask {
    pub person: String,
    pub machine: Machine,
    pub at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct MachineAsk {
    pub ask: Signed,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct Done {
    pub ok: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PersonExtend {
    pub links: Vec<Signed>,
    pub boxes: Vec<PersonBox>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct MachineDismiss {
    pub machine: String,
}

/// A machine that goes says so ([`LEAVE_DOMAIN`]). It cannot take itself out of the chain, as it would know the key
/// that comes next; another machine of the person does, and only on this word of its own.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Leave {
    pub person: String,
    /// The chain it is in.
    pub genesis: String,
    pub machine: String,
    pub at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct MachineLeave {
    pub leave: Signed,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct StateGet {
    /// The version the client has; the answer has no `full` when it is still the current one.
    #[serde(default)]
    pub known: Option<u64>,
    /// The number of the last key batch the client has.
    #[serde(default)]
    pub keys_after: u64,
}

/// A signed [`crate::conversation::KeyBatch`] and its number.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct StoredKeys {
    pub n: u64,
    pub signed: Signed,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct StateAnswer {
    pub version: u64,
    pub now: i64,
    /// The last number of each conversation the person may read.
    pub heads: BTreeMap<String, u64>,
    pub full: Option<FullState>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct FullState {
    /// Everybody of the team, also who is not in the chat yet.
    pub team: Vec<Member>,
    /// Who is in the chat, with their machines.
    pub people: Vec<PersonRecord>,
    /// The key batches of the private conversations this person is in, after `keys_after`.
    pub keys: Vec<StoredKeys>,
    pub reads: BTreeMap<String, u64>,
    /// How far the person read the threads they opened.
    #[serde(default)]
    pub threads: Vec<ThreadRead>,
    pub muted: Vec<String>,
    /// New machines of this person that wait for an answer.
    pub asks: Vec<Signed>,
    /// Machines of this person that said they go ([`Leave`]) and are still in the chain.
    #[serde(default)]
    pub left: Vec<Signed>,
    /// The person's shared secrets, sealed to the calling machine.
    pub boxes: Vec<PersonBox>,
    /// Only for a machine that waits to be let in, which gets the open channels alone: how many private conversations
    /// of this person there are besides.
    #[serde(default)]
    pub locked: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct EntriesGet {
    pub conversation: String,
    #[serde(default)]
    pub after: u64,
    #[serde(default)]
    pub limit: Option<u32>,
}

/// An entry with its place. When its author took it back `signed` is none, and `id` says which it was.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Stored {
    pub conversation: String,
    pub seq: u64,
    /// When the server got it.
    pub at: i64,
    pub signed: Option<Signed>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct EntriesAnswer {
    pub entries: Vec<Stored>,
    pub head: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Append {
    pub entry: Signed,
    /// Kept together with the entry: the key of a new conversation, or of its new members.
    #[serde(default)]
    pub keys: Vec<Signed>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Appended {
    pub seq: u64,
    pub at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct KeysAdd {
    pub keys: Vec<Signed>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ThreadRead {
    pub conversation: String,
    /// The message the thread is about.
    pub thread: String,
    pub seq: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ReadMark {
    pub conversation: String,
    /// One of its threads, which is read by itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<String>,
    pub seq: u64,
    /// Put the mark back, to make messages unread again.
    #[serde(default)]
    pub back: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct MuteSet {
    pub conversation: String,
    pub muted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Typing {
    pub conversation: String,
    #[serde(default)]
    pub thread: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct FilePut {
    pub conversation: String,
    pub id: String,
    pub index: u32,
    pub total: u32,
    /// Base64url.
    pub data: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct FileGet {
    pub conversation: String,
    pub id: String,
    pub index: u32,
}

/// A file that this person put and sent in no message. In a private conversation the server has their word for that.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct FileDrop {
    pub conversation: String,
    pub id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct FileChunk {
    pub total: u32,
    pub data: String,
}

/// What the server calls a client's [`sink`] with.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    /// Something of [`StateAnswer`] changed.
    State {
        version: u64,
    },
    Entry {
        entry: Stored,
    },
    Read {
        conversation: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        thread: Option<String>,
        seq: u64,
    },
    Typing {
        conversation: String,
        thread: Option<String>,
        person: String,
    },
    // A client of the first release does not know the ones from here on. They go only to who says [`PEOPLE`], and what
    // happens within a few seconds goes as one.
    /// Who is at one of their machines now, and who at none any more.
    Presence {
        people: BTreeMap<String, bool>,
    },
    /// What people say of themselves now.
    Person {
        people: BTreeMap<String, About>,
    },
}
