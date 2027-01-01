//! Which device and app a person wrote a message on (`options.from` of
//! `harness::send`), so that "here" in their words means that device.
//!
//! **A claim of the client, never a proof.** It is for understanding words: no
//! policy, limit, approval or key reads it. The name is somebody's own text, so
//! it goes to a model as one bounded line that can neither end its brackets nor
//! open a tag.
//!
//! It is kept with the message (`from`, beside `sender`: a message with a
//! sender is not the words of the person here, and has no `from`). The line for
//! the model is told when the device changes, not with every message:
//!
//! - iii's own agent gets it in the request, at the head of the message
//!   ([`mark`]). Which messages have one follows from the messages before it
//!   alone, so every later request repeats the same bytes and the prompt cache
//!   keeps its prefix. A compaction that took the line away gets it told again.
//! - Another harness's agent has a conversation of its own, so its turn record
//!   keeps the line it was told last ([`for_agent`]). One that starts over
//!   reads the lines in the conversation it is handed ([`crate::handoff`]).

use std::collections::{HashMap, HashSet};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::calling_chat::Sender;
use crate::clients::session::LoadedEntry;
use crate::config::WorkerConfig;
use crate::delegation::COMMAND_PREFIXES;
use crate::sender_note::plain;
use crate::side_chat::SUMMARY_PROMPT;
use crate::types::content::ContentBlock;
use crate::types::message::AgentMessage;

/// The longest of each, in characters.
const NAME_MAX: usize = 40;
const FORM_MAX: usize = 20;
const SYSTEM_MAX: usize = 40;
const APP_MAX: usize = 60;

/// How each line begins. acp-client knows it in an agent's history by these
/// words (`history.rs`, `SENT_FROM`).
const HEAD: &str = "[This message was sent from ";
/// The person wrote on, and nothing says where: "here" is no longer the device
/// told before.
const UNKNOWN: &str =
    "[This message was sent from a device that is not known, not the one named before.]";

/// The device and app a message was written on, as the client that sent it
/// says. Understanding "here" is all it is for: nothing is allowed because of
/// it. Texts are cut to one short line.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SentFrom {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<Device>,
    /// Its operating system: `macOS`, `Android`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system: Option<String>,
    /// The app it was written in: `iii in Chrome`, `iii Mobile`, `Slack`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Device {
    /// What the person calls it. Send one only when they named it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// `computer`, `phone`, `tablet`, or the client's own word.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub form: Option<String>,
}

fn short(text: Option<&str>, max: usize) -> Option<String> {
    text.map(|text| plain(text, max))
        .filter(|text| !text.is_empty())
}

impl SentFrom {
    /// Its texts bounded, `None` when they say nothing.
    fn bounded(&self) -> Option<Self> {
        let device = self.device.as_ref();
        let device = Device {
            name: short(device.and_then(|d| d.name.as_deref()), NAME_MAX),
            form: short(device.and_then(|d| d.form.as_deref()), FORM_MAX),
        };
        let bounded = Self {
            device: (device != Device::default()).then_some(device),
            system: short(self.system.as_deref(), SYSTEM_MAX),
            app: short(self.app.as_deref(), APP_MAX),
        };
        (bounded != Self::default()).then_some(bounded)
    }

    /// The line that tells a model; `None` when it says nothing.
    fn note(&self) -> Option<String> {
        let Self {
            device,
            system,
            app,
        } = self.bounded()?;
        let is_a_device = device.is_some() || system.is_some();
        let Device { name, form } = device.unwrap_or_default();
        let about = [form, system, app].into_iter().flatten();
        let about = about.collect::<Vec<_>>().join(", ");
        let what = match (name, about.is_empty()) {
            (Some(name), true) => format!("\"{name}\""),
            (Some(name), false) => format!("\"{name}\" ({about})"),
            (None, _) => about,
        };
        let here = if is_a_device {
            " \"Here\" and \"this device\" in the person's words mean that device. Your tools may \
             run on another machine."
        } else {
            ""
        };
        Some(format!("{HEAD}{what}.{here}]"))
    }
}

/// What a send keeps of what its client said: nothing when the Chat setting is
/// off, or when another chat or worker is known to have sent it.
pub fn of_send(
    cfg: &WorkerConfig,
    from: Option<&SentFrom>,
    sender: Option<&Sender>,
) -> Option<SentFrom> {
    if !cfg.tell_device || sender.is_some() {
        return None;
    }
    from?.bounded()
}

/// What a message's marks say of its device.
enum Said {
    Line(String),
    /// A person wrote it, on nobody knows what.
    Unknown,
    /// No person's message: "here" stays what it was.
    Nothing,
}

fn said(from: Option<&SentFrom>, sender: Option<&Sender>, origin: Option<&Value>) -> Said {
    if sender.is_some() || origin.is_some() {
        return Said::Nothing;
    }
    match from.and_then(SentFrom::note) {
        Some(line) => Said::Line(line),
        None => Said::Unknown,
    }
}

/// What the harness sends in the user role itself, without an origin.
fn is_the_harness_own(text: &str) -> bool {
    text == SUMMARY_PROMPT || crate::ask_store::ran_out(text)
}

/// The line to tell after `told`, if the device is another one.
fn changed(told: Option<&str>, said: Said) -> Option<String> {
    let line = match said {
        Said::Line(line) => line,
        // Where no device was ever named, nothing is taken back.
        Said::Unknown => told.map(|_| UNKNOWN.to_string())?,
        Said::Nothing => return None,
    };
    (told != Some(line.as_str())).then_some(line)
}

/// Goes through a conversation in order and says which messages need a line.
#[derive(Default)]
pub(crate) struct Teller {
    told: Option<String>,
}

impl Teller {
    /// The line that goes with the message of `entry`.
    pub(crate) fn line(&mut self, entry: &LoadedEntry) -> Option<String> {
        let line = changed(self.told.as_deref(), said_by(entry))?;
        self.told = Some(line.clone());
        Some(line)
    }

    /// The line that counts for the message of `entry`, once [`line`](Self::line)
    /// has read it: also where it isn't told again. None for what no person wrote.
    pub(crate) fn here(&self, entry: &LoadedEntry) -> Option<String> {
        match said_by(entry) {
            Said::Nothing => None,
            _ => self.told.clone(),
        }
    }
}

/// What a stored entry says of its device.
fn said_by(entry: &LoadedEntry) -> Said {
    let Some(AgentMessage::User(user)) = &entry.message else {
        return Said::Nothing;
    };
    if entry.from.is_none() && is_the_harness_own(&ContentBlock::join_text(&user.content)) {
        return Said::Nothing;
    }
    let (from, sender) = (entry.from.as_ref(), entry.sender.as_ref());
    said(from, sender, entry.origin.as_ref())
}

/// Put the line at the head of each message of the window `shown` whose device
/// is not the one told before it.
pub(crate) fn mark(shown: &mut [(String, AgentMessage)], entries: &[LoadedEntry]) {
    if entries.iter().all(|entry| entry.from.is_none()) {
        return;
    }
    let by_id: HashMap<&str, &LoadedEntry> = entries
        .iter()
        .map(|entry| (entry.entry_id.as_str(), entry))
        .collect();
    let mut teller = Teller::default();
    for (id, message) in shown {
        let line = by_id.get(id.as_str()).and_then(|entry| teller.line(entry));
        if let (Some(line), AgentMessage::User(user)) = (line, message) {
            user.content.insert(0, ContentBlock::text(line));
        }
    }
}

/// A compaction in this step kept the messages of the window `shown` from
/// `tail` on: mark them as every later step will, whose window opens there.
/// Whether any changed.
pub(crate) fn mark_kept(
    kept: &mut Vec<AgentMessage>,
    shown: &[(String, AgentMessage)],
    tail: usize,
    entries: &[LoadedEntry],
) -> bool {
    let ids = shown.get(tail..).unwrap_or_default();
    if ids.len() != kept.len() || entries.iter().all(|entry| entry.from.is_none()) {
        return false;
    }
    let lines: HashSet<String> = lines(entries).collect();
    let before = kept.clone();
    let mut again: Vec<_> = ids
        .iter()
        .map(|(id, _)| id.clone())
        .zip(kept.drain(..))
        .collect();
    for (_, message) in &mut again {
        let AgentMessage::User(user) = message else {
            continue;
        };
        if let Some(ContentBlock::Text { text, .. }) = user.content.first()
            && user.content.len() > 1
            && lines.contains(text)
        {
            user.content.remove(0);
        }
    }
    mark(&mut again, entries);
    kept.extend(again.into_iter().map(|(_, message)| message));
    *kept != before
}

/// Every line [`mark`] may have put into a request of `entries`.
pub(crate) fn lines(entries: &[LoadedEntry]) -> impl Iterator<Item = String> + '_ {
    let mut named = entries
        .iter()
        .filter_map(|entry| entry.from.as_ref()?.note())
        .peekable();
    let unknown = named.peek().map(|_| UNKNOWN.to_string());
    named.chain(unknown)
}

/// The line another harness's agent gets with `message`, which was told `told`
/// last. A command is one from its first character on: the line waits for the
/// next message.
pub(crate) fn for_agent(
    told: Option<&str>,
    message: &AgentMessage,
    from: Option<&SentFrom>,
    sender: Option<&Sender>,
    origin: Option<&Value>,
) -> Option<String> {
    let AgentMessage::User(user) = message else {
        return None;
    };
    let text = ContentBlock::join_text(&user.content);
    if text.trim_start().starts_with(COMMAND_PREFIXES)
        || from.is_none() && is_the_harness_own(&text)
    {
        return None;
    }
    changed(told, said(from, sender, origin))
}

/// `message` with `line` at its head, for a harness that takes nothing beside
/// a message.
pub(crate) fn at_head(message: &AgentMessage, line: &str) -> AgentMessage {
    let mut message = message.clone();
    if let AgentMessage::User(user) = &mut message {
        user.content.insert(0, ContentBlock::text(line));
    }
    message
}

/// Put `line` beside the message in what the worker gets, after what was said
/// aloud before it ([`crate::said::put`]), where the harness declares `said`: in
/// the message, Claude Code would show the agent the person's words as pasted
/// text, and other agents name their session after it.
pub(crate) fn beside(line: &str, payload: &mut Value) {
    payload["said"] = match payload["said"].as_str() {
        Some(said) => json!(format!("{said}\n{line}")),
        None => json!(line),
    };
}

#[cfg(test)]
#[path = "sent_from_tests.rs"]
mod tests;
