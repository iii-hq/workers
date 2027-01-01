//! A voice message as it is spoken.

use std::sync::Arc;

use iii_chat_protocol::Res;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::file::decode;
use super::{DONE, Empty, add, conversation, yes};
use crate::chat::Chat;
use crate::voice::{self, As, Service};

#[derive(Debug, Deserialize, JsonSchema)]
struct BeginInput {
    /// Where it will be sent: its id, `#channel` or `@person`.
    conversation: String,
    /// Have it written down, too, by whom the person chose in the settings of the Voice worker.
    #[serde(default = "yes")]
    words: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct AudioInput {
    id: String,
    /// 0 for the first part, then one more for each. One that is sent again is taken once.
    seq: u64,
    /// Base64: 16 kHz, one channel, 16 bits, little-endian.
    #[serde(default)]
    pcm16: String,
    /// Nothing comes after it.
    #[serde(default)]
    #[allow(dead_code)]
    last: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct EndInput {
    id: String,
    /// `voice`: a voice message to send. `words`: only what was said, for the field. `drop`: nothing.
    #[serde(rename = "as")]
    what: As,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct AgreeInput {
    /// The recording that asked.
    id: String,
    /// The `service` of its `ask`.
    service: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct ForgetInput {
    /// One of `chat-client::voice::agreed`.
    service: String,
}

#[derive(Debug, Serialize, JsonSchema)]
struct Agreed {
    services: Vec<Service>,
}

pub(super) fn register(chat: &Arc<Chat>) {
    voice::register(chat);
    add(
        chat,
        "chat-client::voice::begin",
        Some("Record a voice message"),
        "Begin a recording for a conversation, of 5 minutes at most. `words` in the answer says whether somebody writes it down, and `why` not. `ask` names a service outside this machine that would, and that hears nothing before the person says yes to it. `chat-client::on-event` tells how it goes, as `voice`.",
        async |chat: Arc<Chat>, input: BeginInput| {
            let session = chat.session()?;
            let id = conversation(&session, &input.conversation, true).await?;
            chat.voice_begin(&id, input.words).await
        },
    );
    add(
        chat,
        "chat-client::voice::agree",
        Some("Let a service write down what you say"),
        "The person says yes to the service that a recording asked for. This machine keeps it for the next ones, and all that was said until now is written down, too. Says as `voice::begin` whether there are words, and why not.",
        async |chat: Arc<Chat>, input: AgreeInput| {
            chat.voice_agree(&input.id, &input.service).await
        },
    );
    add(
        chat,
        "chat-client::voice::agreed",
        Some("See who may hear you"),
        "The services outside this machine that the person said yes to here.",
        async |chat: Arc<Chat>, _: Empty| {
            let services = chat.session()?.core().store.agreed()?;
            Ok(Agreed { services })
        },
    );
    add(
        chat,
        "chat-client::voice::forget",
        Some("Let a service hear you no more"),
        "Take back a yes. A service that listens now hears no more; what is being recorded goes on.",
        async |chat: Arc<Chat>, input: ForgetInput| {
            chat.voice_forget(&input.service).await?;
            Ok(Empty {})
        },
    );
    add(
        chat,
        "chat-client::voice::audio",
        None,
        "Internal: the next part of a recording. What was begun and is not touched for 5 minutes is thrown away.",
        async |chat: Arc<Chat>, input: AudioInput| {
            let part = decode(&input.pcm16)?;
            chat.voice_audio(&input.id, input.seq, part).await?;
            Ok(DONE)
        },
    );
    add(
        chat,
        "chat-client::voice::end",
        Some("End a recording"),
        "End a recording: as the `voice` that `chat-client::message::send` takes, with its sound as a file of the conversation, as the words that were heard, or as nothing. When it fails it can be asked for again: with the code `NO_WORDS` nothing was heard, and it can still be a voice message.",
        async |chat: Arc<Chat>, input: EndInput| -> Res<_> {
            chat.voice_end(&input.id, input.what).await
        },
    );
}
