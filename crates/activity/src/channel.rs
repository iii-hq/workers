//! The attention channel contract (company view §1.7): how a messaging worker
//! (Slack, Telegram, WhatsApp, e-mail) carries "needs you" to the person and
//! brings their answer back.
//!
//! The control plane decides when to deliver and what goes (only a
//! [`ChannelItem`], a closed list of keys). The worker carries the item and
//! brings back the answer of whoever answered it in the channel. A worker becomes a channel by registering `<c>::attention::deliver`
//! (with the [`ChannelManifest`] in its metadata) and `<c>::attention::withdraw`;
//! the control plane finds it the way it finds providers. Both functions run
//! only for the control-plane worker ([`crate::CallerCheck`]).
//!
//! The worker calls back `control-plane::channels::pair` to say where to send
//! (the chat that sent `/start` or the first message, the configured address,
//! the channel the installed app posts to), and `control-plane::channels::reply`
//! when somebody presses a button or answers an item. The control plane checks
//! the caller is the worker that registers the channel's `deliver`.
//!
//! The first `pair` connects the channel. From then on only the person changes
//! where it sends, in the Console, and only that place answers (D-81): any
//! other `pair` is a request the person accepts or refuses.
//!
//! Messages people send the person (stage 4, D80) take the same shape: a
//! worker whose manifest names [`InboundManifest`] reports each message
//! addressed to the person with `control-plane::messages::received`
//! ([`InboundMessage`]) and sends the person's answer back with
//! `<c>::inbound::reply` ([`InboundReplyRequest`]), which only the control
//! plane calls. The control plane links the message to a project, prepares its
//! context and keeps the thread; the worker only carries.

use crate::caller::{CONTROL_PLANE_REFERENCE, CallerCheck};
use crate::provider::internal_metadata;
use iii_sdk::{CallRequest, Error, IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::future::Future;
use std::sync::Arc;

/// Metadata key on `<c>::attention::deliver` that carries the [`ChannelManifest`].
pub const CHANNEL_METADATA_KEY: &str = "iii.attention_channel";
/// Version of this contract, written in every manifest and item.
pub const CHANNEL_CONTRACT: u32 = 1;
/// What a channel worker calls to say where the channel sends.
pub const PAIR_FN: &str = "control-plane::channels::pair";
/// What a channel worker calls when the person answers an item.
pub const REPLY_FN: &str = "control-plane::channels::reply";
/// What a channel worker calls to learn where the channel sends now.
pub const DESTINATION_FN: &str = "control-plane::channels::destination";
/// What a channel worker calls with a message addressed to the person.
pub const RECEIVED_FN: &str = "control-plane::messages::received";
/// Version of the inbound message contract, written in every [`InboundMessage`].
pub const INBOUND_CONTRACT: u32 = 1;
/// What a chat that asked to receive (`/start`) is told while the channel sends
/// somewhere else ([`PairResponse::pending`]). The same before the person
/// decides, after they refused and each time it asks: it says nothing of the
/// owner, nor of what the machine does.
pub const ACCEPT_FIRST: &str = "The owner of this machine has to accept this chat first.";
/// What whoever answers from a place the channel does not send to is told
/// (`not_destination`).
pub const CANNOT_ANSWER: &str = "Nothing was changed: this chat can't answer that.";
/// The longest text of one message the control plane keeps (the chat's limit).
pub const MAX_INBOUND_TEXT: usize = 24 * 1024;
/// The most earlier messages the first message of a thread carries.
pub const MAX_EARLIER: usize = 10;

/// What goes in the `metadata` of `<c>::attention::deliver`, under
/// [`CHANNEL_METADATA_KEY`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ChannelManifest {
    pub contract: u32,
    /// `slack`, `telegram`, `whatsapp`, `email`, ... free text.
    pub channel: String,
    /// What the Console shows ("Slack").
    pub label: String,
    pub deliver: String,
    pub withdraw: String,
    /// How the channel learns where to send: `message` (the chat that sends
    /// `/start` or the first message) or `config` (the worker's configuration:
    /// an e-mail address, the channel an installed app posts to).
    pub pairing: String,
    /// Optional `<c>::attention::status`: whether the channel is ready, its
    /// account and, on WhatsApp's Cloud API, the 24-hour window
    /// ([`StatusResponse`]). A worker without it shows only what the control
    /// plane knows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// Optional `<c>::origin::link`: the address of the thread or conversation
    /// that started a piece of work, from its `started_from_ref` ([`LinkRequest`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    /// Optional `<c>::attention::connect`: the person's Connect and Disconnect
    /// in the Console ([`ConnectRequest`]). Without it the worker learns of a
    /// Disconnect only when it starts again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connect: Option<String>,
    /// Present when the worker reports messages addressed to the person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inbound: Option<InboundManifest>,
}

/// How a channel carries messages addressed to the person.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct InboundManifest {
    /// `<c>::inbound::reply`.
    pub reply: String,
    /// Who the answer goes out as.
    pub sends_as: SendsAs,
}

impl InboundManifest {
    /// `prefix` is the worker's function prefix (`slack`, `telegram-bot`).
    pub fn new(prefix: &str, sends_as: SendsAs) -> Self {
        Self {
            reply: format!("{prefix}::inbound::reply"),
            sends_as,
        }
    }
}

/// Who an answer goes out as in the channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SendsAs {
    /// As the person (Slack with a user token, e-mail, WhatsApp's paired phone).
    Person,
    /// As the worker's bot, signed with the person's name (Slack without a user
    /// token, Telegram).
    Bot,
    /// From a business number (WhatsApp's Cloud API).
    Number,
}

impl ChannelManifest {
    pub fn new(channel: &str, label: &str, pairing: &str) -> Self {
        Self {
            contract: CHANNEL_CONTRACT,
            channel: channel.to_owned(),
            label: label.to_owned(),
            deliver: format!("{channel}::attention::deliver"),
            withdraw: format!("{channel}::attention::withdraw"),
            pairing: pairing.to_owned(),
            status: None,
            link: None,
            connect: None,
            inbound: None,
        }
    }

    /// The function `metadata` value: `{"iii.attention_channel": <manifest>, "internal": true}`.
    pub fn to_metadata(&self) -> Value {
        let mut metadata = internal_metadata();
        if let Some(map) = metadata.as_object_mut() {
            map.insert(
                CHANNEL_METADATA_KEY.to_owned(),
                serde_json::to_value(self).unwrap_or(Value::Null),
            );
        }
        metadata
    }

    /// Reads the manifest out of a function's `metadata`.
    pub fn from_metadata(metadata: &Value) -> Option<Self> {
        serde_json::from_value(metadata.get(CHANNEL_METADATA_KEY)?.clone()).ok()
    }
}

/// An answer an item offers in the channel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ChannelAction {
    /// `approve`, `deny`, `answer` or `dismiss`.
    pub id: String,
    pub label: String,
}

/// A question's text and options: only on a channel set to `answer`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ChannelQuestion {
    pub text: String,
    #[serde(default)]
    pub options: Vec<String>,
    #[serde(default)]
    pub multiple: bool,
}

/// What an approval asks for, in words for whoever decides: today, a fix that
/// asks to be sent to GitHub.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ChannelAsks {
    /// "Send Fix #10 to GitHub and open its pull request".
    pub title: String,
    /// One line for each change, with its files and whether it was tested. The
    /// agent's words only with Conversations on, and the files only of a
    /// project whose names are shared; empty otherwise.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changes: Vec<String>,
}

/// The only thing a channel receives. The control plane builds it from a
/// closed list of keys: never an activity's name, arguments or output, and
/// files only in [`ChannelAsks::changes`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ChannelItem {
    pub contract: u32,
    /// 128 random bits, mapped to the item only in the machine's database.
    pub item_ref: String,
    /// The machine's name.
    pub machine: String,
    /// The project's name; `None` for "Other work".
    #[serde(default)]
    pub project: Option<String>,
    /// `approval`, `question`, `failure`, `orphan`, `terminal_wait` (an agent
    /// in a terminal waits for the person) or `test` (the person's "Send a test").
    pub kind: String,
    /// `info`, `warning` or `critical`.
    pub severity: String,
    /// The label of the activity's kind ("Agent session", "Subagent"), or on a
    /// `terminal_wait` the agent's fixed name ("Claude Code", "Codex"); never
    /// the activity's name.
    pub who: String,
    /// Only on an approval: the function asked for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub function_id: Option<String>,
    /// Only on an approval that has words of its own: what to show in place of
    /// `who` and `function_id`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asks: Option<ChannelAsks>,
    /// Only on a question, and only when the channel is set to `answer`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question: Option<ChannelQuestion>,
    /// Empty on an item that only informs (failure, orphan, ...).
    #[serde(default)]
    pub actions: Vec<ChannelAction>,
    pub created_at: i64,
}

/// To whom: the sender id the channel was paired with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DeliverTo {
    pub sender_id: String,
}

/// The input of `<c>::attention::deliver`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DeliverRequest {
    pub item: ChannelItem,
    pub to: DeliverTo,
    /// Only when the item's work was started from this channel: the
    /// `started_from_ref` the worker wrote. When that conversation is at the
    /// destination it asks there itself, and the worker answers
    /// `already_in_thread`; from anywhere else the item goes to the destination.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin_ref: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DeliverResponse {
    pub delivered: bool,
    /// Why not: `already_in_thread` (the session's own thread carries it), or a
    /// short code of the platform's error.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// The input of `<c>::attention::withdraw`: the item closed, take its buttons
/// away and say where it was resolved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WithdrawRequest {
    pub item_ref: String,
    /// `approved`, `denied`, `answered`, `dismissed`, `closed`, or `moved`: the
    /// channel sends somewhere else now, and the item is still open there. Take
    /// the buttons away and write nothing new.
    pub outcome: String,
    /// `console`, `iii_cloud`, `slack`, `telegram`, ... where it was resolved;
    /// empty when nobody resolved it (it closed on its own: the work ended, it
    /// expired), and then the message says only that it closed.
    #[serde(rename = "where")]
    pub resolved_in: String,
    /// The option the person chose, sent only to the channel where they
    /// answered and only when it is set to `answer`, so the message can say
    /// "@ana answered <answer>".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
    /// Who answered, as the channel itself said it ("@ana"): sent only to the
    /// channel where they answered. Anybody there may: it is not always the
    /// person this machine is of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WithdrawResponse {}

/// Where the channel sends: a chat, a user, an address.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PairSender {
    pub id: String,
    /// What the Console shows next to the channel ("@ana", a masked address).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// The input of `control-plane::channels::pair`. It connects a channel that
/// sends nowhere; it never changes where one already sends: only the person
/// does, in the Console (D-81).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PairRequest {
    pub channel: String,
    pub sender: PairSender,
    /// What makes the worker say it. None of them connects a channel the person
    /// disconnected: only their Connect does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<PairedBy>,
    /// The message that connects the channel, when nothing else takes it: the
    /// person reads it with who the channel now sends to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

/// What makes a worker say where its channel sends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PairedBy {
    /// Its configuration, as it starts or when it changes. While the channel
    /// sends somewhere else, a change of it becomes a request to the person.
    Config,
    /// Somebody wrote while the worker knew of nowhere to send. It asks for
    /// nothing: while the channel sends somewhere else, nothing comes of it.
    Message,
    /// Somebody asked for it: `/start`, or Connect in the Console. While the
    /// channel sends somewhere else, it becomes a request to the person.
    Request,
}

/// The input of `<c>::attention::connect`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ConnectRequest {
    /// `false`, the person disconnected the channel: the worker forgets where
    /// it sends, at once. Until they connect it, nobody is who it sends to: it
    /// takes no decision, and what anybody writes is a message for the person.
    /// `true` without `sends_to`, it is as a new channel: a worker whose
    /// configuration says where it sends calls `channels::pair`
    /// ([`PairedBy::Request`]); one that learns it from a message waits for it.
    pub connected: bool,
    /// Where the channel sends, by the person's word: the worker sends there
    /// from now on and nowhere else.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sends_to: Option<String>,
    /// The person typed `sends_to`: it may be no id, or nowhere this worker
    /// reaches. The answer says the place it names; one it cannot reach is
    /// [`unknown_destination`], and then nothing changes. Without this,
    /// `sends_to` is the `sender.id` of a `pair`, and it is taken as it is.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub check: bool,
    /// It is news to that place: the worker says there, once, what it receives
    /// from now on and from which machine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine_name: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ConnectResponse {
    /// The place a `check` named, by the id its messages come with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sends_to: Option<PairSender>,
}

/// The error of a [`ConnectRequest::check`]: the worker cannot send there.
/// `message` is shown to the person: what is wrong and what to do.
pub fn unknown_destination(message: &str) -> Error {
    Error::Remote {
        code: "unknown_destination".into(),
        message: message.to_owned(),
        stacktrace: None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PairResponse {
    pub paired: bool,
    /// The machine's name, for the confirmation the worker sends back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine_name: Option<String>,
    /// The `sender.id` the channel was already sending to. With `paired: false`
    /// it still does, and the worker keeps that one. With `paired: false` and
    /// no `sends_to`, the person disconnected the channel
    /// ([`ConnectRequest::connected`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sends_to: Option<String>,
    /// The person was asked, and has to accept it first: the worker says
    /// [`ACCEPT_FIRST`] in the chat that asked.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pending: bool,
}

/// The input of `control-plane::channels::destination`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DestinationRequest {
    pub channel: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DestinationResponse {
    /// The `sender.id` the channel sends to; `None` when it sends nowhere.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sends_to: Option<String>,
    /// The person disconnected the channel: nobody decides there.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub disconnected: bool,
}

/// What the person chose or wrote.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReplyInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub option: Option<String>,
    /// The option by its place, from 0 ("A" or "1" in the reply); the control
    /// plane turns it into the item's option.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub option_index: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

/// Who answered, for the record: whether they may is a matter of where
/// ([`ChannelReply::given_in`]).
/// `verified` is the worker's word that the platform proved it (a signed
/// payload, `from.id`, an HMAC webhook, DKIM aligned with `From`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReplySender {
    pub id: String,
    pub verified: bool,
    /// How the channel shows who answered ("@ana"): the record of who
    /// answered says it, else the id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// The input of `control-plane::channels::reply`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ChannelReply {
    pub channel: String,
    pub item_ref: String,
    pub action_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<ReplyInput>,
    pub sender: ReplySender,
    /// Where the answer was given, by the id [`PairSender`] has there: only the
    /// place the channel sends to now answers, whatever message it answers.
    /// Without it, `sender.id` is that place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub given_in: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReplyResponse {
    /// `applied` or `refused`.
    pub result: String,
    /// Why it was refused (`not_destination`, an item already closed, an option
    /// that does not exist): the worker answers in the channel without naming
    /// the item.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// With `item_closed`: the decision that came first, when it is known. Its
    /// words are [`decided_before`]'s.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub standing: Option<String>,
}

/// The input of `<c>::attention::status`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StatusRequest {}

/// A messaging window the platform imposes (WhatsApp's 24 hours since the
/// person last wrote): while closed, `deliver` answers `window_closed`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ChannelWindow {
    pub open: bool,
    /// When it closes, in Unix milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<i64>,
}

/// What `<c>::attention::status` answers.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StatusResponse {
    /// The worker can deliver now (configured and connected).
    pub ready: bool,
    /// The workspace or account it sends from ("Acme", "bot@acme.dev").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<ChannelWindow>,
    /// The person's name as this channel shows them to others ("Ada").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub person: Option<String>,
    /// Since when nothing is missing (Unix ms): whatever arrived after it was
    /// or will be reported, also what came while the worker was off. The
    /// control plane names the channel in "Off from … to …" when this is not
    /// known, or is later than when the machine went off (D-83).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_since: Option<i64>,
}

/// The input of `<c>::origin::link`: the `started_from_ref` the worker wrote.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LinkRequest {
    #[serde(rename = "ref")]
    pub origin_ref: String,
}

/// The address of the thread or conversation; `None` when the worker no
/// longer knows the ref. It never leaves the machine.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LinkResponse {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// Registers `<c>::attention::deliver` (with the manifest in its metadata) and
/// `<c>::attention::withdraw`; both refuse every caller but the control plane.
pub fn register<D, DFut, W, WFut>(
    iii: &IIIClient,
    manifest: &ChannelManifest,
    deliver: D,
    withdraw: W,
) where
    D: Fn(DeliverRequest) -> DFut + Send + Sync + 'static,
    DFut: Future<Output = Result<DeliverResponse, Error>> + Send + 'static,
    W: Fn(WithdrawRequest) -> WFut + Send + Sync + 'static,
    WFut: Future<Output = Result<WithdrawResponse, Error>> + Send + 'static,
{
    let check = Arc::new(CallerCheck::new(CONTROL_PLANE_REFERENCE));
    let deliver = Arc::new(deliver);
    let (client, gate) = (iii.clone(), check.clone());
    iii.register_function(
        manifest.deliver.clone(),
        RegisterFunction::new_async(move |req: DeliverRequest| {
            let (client, gate, deliver) = (client.clone(), gate.clone(), deliver.clone());
            async move {
                gate.require(&client).await?;
                deliver(req).await
            }
        })
        .description("Delivers an item that needs the person; only the control plane may call it.")
        .metadata(manifest.to_metadata()),
    );
    let withdraw = Arc::new(withdraw);
    let client = iii.clone();
    iii.register_function(
        manifest.withdraw.clone(),
        RegisterFunction::new_async(move |req: WithdrawRequest| {
            let (client, gate, withdraw) = (client.clone(), check.clone(), withdraw.clone());
            async move {
                gate.require(&client).await?;
                withdraw(req).await
            }
        })
        .description("Takes a delivered item's buttons away; only the control plane may call it.")
        .metadata(internal_metadata()),
    );
}

/// Registers the manifest's optional `status` function (when it names one);
/// only the control plane may call it.
pub fn register_status<S, SFut>(iii: &IIIClient, manifest: &ChannelManifest, status: S)
where
    S: Fn(StatusRequest) -> SFut + Send + Sync + 'static,
    SFut: Future<Output = Result<StatusResponse, Error>> + Send + 'static,
{
    let Some(id) = manifest.status.clone() else {
        return;
    };
    let check = Arc::new(CallerCheck::new(CONTROL_PLANE_REFERENCE));
    let status = Arc::new(status);
    let client = iii.clone();
    iii.register_function(
        id,
        RegisterFunction::new_async(move |req: StatusRequest| {
            let (client, gate, status) = (client.clone(), check.clone(), status.clone());
            async move {
                gate.require(&client).await?;
                status(req).await
            }
        })
        .description(
            "Says whether the channel can deliver now; only the control plane may call it.",
        )
        .metadata(internal_metadata()),
    );
}

/// Registers the manifest's optional `connect` function (when it names one);
/// only the control plane may call it.
pub fn register_connect<C, CFut>(iii: &IIIClient, manifest: &ChannelManifest, connect: C)
where
    C: Fn(ConnectRequest) -> CFut + Send + Sync + 'static,
    CFut: Future<Output = Result<ConnectResponse, Error>> + Send + 'static,
{
    let Some(id) = manifest.connect.clone() else {
        return;
    };
    let check = Arc::new(CallerCheck::new(CONTROL_PLANE_REFERENCE));
    let connect = Arc::new(connect);
    let client = iii.clone();
    iii.register_function(
        id,
        RegisterFunction::new_async(move |req: ConnectRequest| {
            let (client, gate, connect) = (client.clone(), check.clone(), connect.clone());
            async move {
                gate.require(&client).await?;
                connect(req).await
            }
        })
        .description(
            "The person connected or disconnected the channel; only the control plane may call it.",
        )
        .metadata(internal_metadata()),
    );
}

/// Registers the manifest's optional `link` function (when it names one);
/// only the control plane may call it.
pub fn register_link<L, LFut>(iii: &IIIClient, manifest: &ChannelManifest, link: L)
where
    L: Fn(LinkRequest) -> LFut + Send + Sync + 'static,
    LFut: Future<Output = Result<LinkResponse, Error>> + Send + 'static,
{
    let Some(id) = manifest.link.clone() else {
        return;
    };
    let check = Arc::new(CallerCheck::new(CONTROL_PLANE_REFERENCE));
    let link = Arc::new(link);
    let client = iii.clone();
    iii.register_function(
        id,
        RegisterFunction::new_async(move |req: LinkRequest| {
            let (client, gate, link) = (client.clone(), check.clone(), link.clone());
            async move {
                gate.require(&client).await?;
                link(req).await
            }
        })
        .description(
            "The address of the thread that started a piece of work; only the control plane may call it.",
        )
        .metadata(internal_metadata()),
    );
}

/// Who wrote a message: what the channel calls them, and whether it is the
/// person (who answered in the channel itself).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct InboundFrom {
    /// The channel's id of the sender (a Slack user, an address, a JID); it
    /// never leaves the machine.
    pub id: String,
    /// The name to show ("Bob").
    pub label: String,
    /// The person themselves, answering in the channel.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub me: bool,
}

/// Why a message is for the person.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InboundWhy {
    /// A direct message to the person.
    Dm,
    /// A mention of the person in a group or channel.
    Mention,
    /// An answer in a thread the person is in.
    Reply,
    /// An e-mail with the person's address in To or Cc.
    To,
    /// Somebody else wrote to the worker's bot.
    Bot,
}

/// Where a message was said.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct InboundWhere {
    pub kind: InboundWhereKind,
    /// "#general", the group's name, the e-mail's subject.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InboundWhereKind {
    Dm,
    Group,
    Channel,
    Email,
}

/// An attachment, by name only: its content never reaches the control plane.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct InboundAttachment {
    pub name: String,
    /// `image`, `file`, `audio`, `video`, ... free text.
    pub kind: String,
}

/// A message said before the first one the worker reports in a thread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EarlierMessage {
    pub message_ref: String,
    pub from: InboundFrom,
    pub text: String,
    pub at: i64,
}

/// The input of `control-plane::messages::received`: one message addressed to
/// the person, or the person's own answer in a thread already reported.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct InboundMessage {
    pub contract: u32,
    /// `slack`, `email`, `whatsapp`, `telegram`: the manifest's `channel`.
    pub channel: String,
    /// The workspace, e-mail account, WhatsApp session or bot it came through.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// The conversation's stable key in the channel, opaque to the control
    /// plane; the worker gets it back in `<c>::inbound::reply`.
    pub thread_ref: String,
    /// This message's id in the channel.
    pub message_ref: String,
    pub from: InboundFrom,
    /// Absent when `from.me`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<InboundWhy>,
    #[serde(rename = "where", default, skip_serializing_if = "Option::is_none")]
    pub place: Option<InboundWhere>,
    /// Plain text, up to [`MAX_INBOUND_TEXT`] bytes.
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<InboundAttachment>,
    /// When it was said, in Unix milliseconds.
    pub at: i64,
    /// Up to [`MAX_EARLIER`], only with the first message of a thread.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub earlier: Vec<EarlierMessage>,
}

/// What `control-plane::messages::received` answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReceivedResponse {
    pub accepted: bool,
    /// The thread's activity id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<String>,
}

/// The input of `<c>::inbound::reply`: the person's answer (or the agent's,
/// on the person's request), sent in the conversation the worker reported.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct InboundReplyRequest {
    pub thread_ref: String,
    pub text: String,
    /// The `message_ref` it answers, where the channel quotes or threads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_reply_to: Option<String>,
}

/// What `<c>::inbound::reply` answers: the message sent, or why the channel
/// refused it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum InboundReplyResponse {
    Sent { message_ref: String, at: i64 },
    Refused { refused: InboundRefusal },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct InboundRefusal {
    pub reason: InboundRefusalReason,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InboundRefusalReason {
    /// WhatsApp's Cloud API: more than 24 hours since the contact wrote.
    WindowClosed,
    /// Slack: answering as the person needs the person's user token.
    NoUserToken,
    /// The channel does not let this account write there.
    NotAllowed,
    /// Anything else the channel answered.
    Failed,
}

impl InboundReplyResponse {
    pub fn refused(reason: InboundRefusalReason) -> Self {
        Self::Refused {
            refused: InboundRefusal { reason },
        }
    }
}

/// Registers the manifest's `inbound.reply` (when it has `inbound`); only the
/// control plane may call it.
pub fn register_inbound_reply<R, RFut>(iii: &IIIClient, manifest: &ChannelManifest, reply: R)
where
    R: Fn(InboundReplyRequest) -> RFut + Send + Sync + 'static,
    RFut: Future<Output = Result<InboundReplyResponse, Error>> + Send + 'static,
{
    let Some(inbound) = manifest.inbound.clone() else {
        return;
    };
    let check = Arc::new(CallerCheck::new(CONTROL_PLANE_REFERENCE));
    let reply = Arc::new(reply);
    let client = iii.clone();
    iii.register_function(
        inbound.reply,
        RegisterFunction::new_async(move |req: InboundReplyRequest| {
            let (client, gate, reply) = (client.clone(), check.clone(), reply.clone());
            async move {
                gate.require(&client).await?;
                reply(req).await
            }
        })
        .description(
            "Sends the person's answer in a conversation this worker reported; only the control plane may call it.",
        )
        .metadata(internal_metadata()),
    );
}

async fn call<Req: Serialize, Resp: serde::de::DeserializeOwned>(
    iii: &IIIClient,
    function_id: &str,
    request: &Req,
) -> Result<Resp, Error> {
    let answer = iii
        .call(CallRequest {
            function_id: function_id.to_owned(),
            payload: serde_json::to_value(request).unwrap_or_default(),
            action: None,
            timeout_ms: Some(15_000),
        })
        .await?;
    serde_json::from_value(answer).map_err(|error| Error::Remote {
        code: "invalid_response".into(),
        message: error.to_string(),
        stacktrace: None,
    })
}

/// Calls `control-plane::channels::pair`.
pub async fn pair(iii: &IIIClient, request: &PairRequest) -> Result<PairResponse, Error> {
    call(iii, PAIR_FN, request).await
}

/// Calls `control-plane::channels::destination`: where the channel sends now, as
/// the person last said. An error is no answer (there is no control plane, or
/// it is not up): the worker goes by what it was last told.
pub async fn destination(iii: &IIIClient, channel: &str) -> Result<DestinationResponse, Error> {
    let channel = channel.to_owned();
    call(iii, DESTINATION_FN, &DestinationRequest { channel }).await
}

/// Calls `control-plane::channels::reply`.
pub async fn reply(iii: &IIIClient, request: &ChannelReply) -> Result<ReplyResponse, Error> {
    call(iii, REPLY_FN, request).await
}

/// Calls `control-plane::messages::received`. A message is delivered when this
/// answers; after an error, [`report_again`] says whether to report it again.
pub async fn received(
    iii: &IIIClient,
    message: &InboundMessage,
) -> Result<ReceivedResponse, Error> {
    call(iii, RECEIVED_FN, message).await
}

/// Whether nobody answered a call: its worker is not up (yet), or went away
/// before it answered. The same call may work in a moment.
pub fn unreachable(error: &Error) -> bool {
    match error {
        Error::NotConnected | Error::Timeout | Error::WebSocket(_) => true,
        Error::Remote { code, .. } => matches!(
            code.to_ascii_lowercase().as_str(),
            "function_not_found" | "invocation_stopped" | "timeout"
        ),
        _ => false,
    }
}

/// The reason of an answer that nobody said was taken or not: it may have
/// counted ([`may_have_counted`]).
pub const NO_ANSWER: &str = "no_answer";

/// What a person is told of an answer that reached nobody.
pub const NOT_DECIDED: &str = "Nothing was decided: the machine did not respond. Try again.";

/// What a person is told of an answer that may have counted: neither that it
/// did nor that it did not. What it was given to closes by itself if it did.
pub const MAYBE_DECIDED: &str = "The machine did not respond in time: your answer may or may not have counted. If this stays open, try again.";

/// What a person is told whose answer came after another one, by the decision
/// that stands: approval-gate's `standing`. `None` when it is not known.
pub fn decided_before(standing: Option<&str>) -> Option<&'static str> {
    match standing? {
        "approved" => Some("It was already approved."),
        "ran" => Some("It was already approved, and it ran."),
        "denied" => Some("It was already denied."),
        _ => None,
    }
}

/// Whether an answer whose call failed may have counted all the same: it ran
/// out of time, or whoever had it went away. A worker on the way passes on the
/// failure of its own call as text (approval-gate does, of the harness), so
/// the text is what is read.
pub fn may_have_counted(error: &impl std::fmt::Display) -> bool {
    let said = error.to_string().to_lowercase();
    [
        "timed out",
        "(timeout)",
        "invocation_stopped",
        "iii is not connected",
        "websocket error",
    ]
    .iter()
    .any(|sign| said.contains(sign))
}

/// What to tell a person whose answer failed with `error`, which they never see.
pub fn unanswered(error: &impl std::fmt::Display) -> &'static str {
    match may_have_counted(error) {
        true => MAYBE_DECIDED,
        false => NOT_DECIDED,
    }
}

/// The same of the rule "approve always" saves, once the answer itself counted.
pub fn rule_not_saved(error: &impl std::fmt::Display) -> &'static str {
    match may_have_counted(error) {
        true => "The rule for later calls may not have been saved.",
        false => "The rule for later calls was not saved.",
    }
}

/// Whether a message `received` failed for is still to be delivered: the
/// worker keeps it and reports it again. Anything but a message the control
/// plane cannot read, `forbidden` included: that is what it answers in its
/// first seconds, before it finds the channel (D-83). Reporting twice is safe,
/// a `message_ref` enters its thread once.
pub fn report_again(error: &Error) -> bool {
    !matches!(error, Error::Remote { code, .. } if code == "invalid_request")
        && !matches!(error, Error::Serde(_))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_that_ran_out_of_time_anywhere_on_its_way_may_have_counted() {
        let remote = |code: &str, message: &str| Error::Remote {
            code: code.into(),
            message: message.into(),
            stacktrace: None,
        };
        let passed_on = |inner: &Error| {
            remote(
                "invocation_failed",
                &format!(
                    "handler error: approval/harness_unavailable: harness::function::resolve failed: {inner}"
                ),
            )
        };
        let gone = remote("invocation_stopped", "the worker left");
        for lost in [
            Error::Timeout,
            Error::NotConnected,
            remote("TIMEOUT", "no answer"),
            gone.clone(),
            passed_on(&Error::Timeout),
            passed_on(&gone),
        ] {
            assert!(may_have_counted(&lost), "{lost}");
            assert_eq!(unanswered(&lost), MAYBE_DECIDED);
        }
        let missing = remote("function_not_found", "approval::resolve");
        for refused in [
            missing.clone(),
            passed_on(&missing),
            remote(
                "invocation_failed",
                "handler error: approval/state_unavailable: no store",
            ),
        ] {
            assert!(!may_have_counted(&refused), "{refused}");
            assert_eq!(unanswered(&refused), NOT_DECIDED);
        }
    }

    /// Only what is known: a word of a newer gate, or none, says nothing.
    #[test]
    fn a_decision_that_came_first_is_said_as_far_as_it_is_known() {
        for (standing, said) in [
            (Some("approved"), Some("It was already approved.")),
            (Some("ran"), Some("It was already approved, and it ran.")),
            (Some("denied"), Some("It was already denied.")),
            (Some("closed"), None),
            (None, None),
        ] {
            assert_eq!(decided_before(standing), said);
        }
    }

    #[test]
    fn the_manifest_names_the_two_functions_and_rides_in_the_metadata() {
        let manifest = ChannelManifest::new("slack", "Slack", "dm");
        assert_eq!(manifest.deliver, "slack::attention::deliver");
        assert_eq!(manifest.withdraw, "slack::attention::withdraw");
        let metadata = manifest.to_metadata();
        assert_eq!(metadata["internal"], true);
        assert_eq!(metadata["iii.attention_channel"]["contract"], 1);
        assert_eq!(metadata["iii.attention_channel"]["pairing"], "dm");
        assert_eq!(ChannelManifest::from_metadata(&metadata), Some(manifest));
        assert_eq!(ChannelManifest::from_metadata(&serde_json::json!({})), None);
        // The optional functions stay out of the metadata until a worker names them.
        assert!(metadata["iii.attention_channel"].get("status").is_none());
        let mut full = ChannelManifest::new("telegram", "Telegram", "message");
        full.deliver = "telegram-bot::attention::deliver".into();
        full.status = Some("telegram-bot::attention::status".into());
        full.link = Some("telegram-bot::origin::link".into());
        full.connect = Some("telegram-bot::attention::connect".into());
        assert_eq!(
            ChannelManifest::from_metadata(&full.to_metadata()),
            Some(full)
        );
    }

    #[test]
    fn a_reply_by_place_and_an_answered_withdrawal_keep_their_wire_names() {
        let input: ReplyInput =
            serde_json::from_value(serde_json::json!({"option_index": 1})).unwrap();
        assert_eq!(input.option_index, Some(1));
        let withdraw = WithdrawRequest {
            item_ref: "r_1".into(),
            outcome: "answered".into(),
            resolved_in: "slack".into(),
            by: None,
            answer: Some("Ship it".into()),
        };
        let wire = serde_json::to_value(&withdraw).unwrap();
        assert_eq!(wire["where"], "slack");
        assert_eq!(wire["answer"], "Ship it");
        let link: LinkRequest = serde_json::from_value(serde_json::json!({"ref": "abc"})).unwrap();
        assert_eq!(link.origin_ref, "abc");
        let status: StatusResponse =
            serde_json::from_value(serde_json::json!({"ready": true, "window": {"open": false}}))
                .unwrap();
        assert_eq!(
            status.window,
            Some(ChannelWindow {
                open: false,
                until: None
            })
        );
    }

    #[test]
    fn a_pairing_says_why_and_a_worker_of_before_says_nothing() {
        let old = serde_json::json!({ "channel": "slack", "sender": { "id": "C1" } });
        let mut request: PairRequest = serde_json::from_value(old.clone()).unwrap();
        assert_eq!(request.by, None);
        assert_eq!(serde_json::to_value(&request).unwrap(), old);
        request.by = Some(PairedBy::Config);
        assert_eq!(serde_json::to_value(&request).unwrap()["by"], "config");
    }

    #[test]
    fn the_withdraw_request_says_where_in_the_documented_key() {
        let request = WithdrawRequest {
            item_ref: "r_1".into(),
            outcome: "approved".into(),
            resolved_in: "console".into(),
            by: None,
            answer: None,
        };
        let json = serde_json::to_value(&request).unwrap();
        assert_eq!(json["where"], "console");
        assert_eq!(
            serde_json::from_value::<WithdrawRequest>(json).unwrap(),
            request
        );
    }

    #[test]
    fn an_inbound_manifest_names_the_reply_and_rides_in_the_channel_manifest() {
        let mut manifest = ChannelManifest::new("telegram", "Telegram", "message");
        manifest.inbound = Some(InboundManifest::new("telegram-bot", SendsAs::Bot));
        let metadata = manifest.to_metadata();
        assert_eq!(
            metadata["iii.attention_channel"]["inbound"],
            serde_json::json!({ "reply": "telegram-bot::inbound::reply", "sends_as": "bot" })
        );
        assert_eq!(ChannelManifest::from_metadata(&metadata), Some(manifest));
        // A manifest of before stage 4 still reads, without `inbound`.
        let old = ChannelManifest::new("slack", "Slack", "dm");
        assert!(
            old.to_metadata()["iii.attention_channel"]
                .get("inbound")
                .is_none()
        );
    }

    #[test]
    fn an_inbound_message_keeps_its_wire_names() {
        let wire = serde_json::json!({
            "contract": 1, "channel": "slack", "account": "T1",
            "thread_ref": "T1:D0BOB", "message_ref": "1700000000.000100",
            "from": { "id": "U0BOB", "label": "Bob" },
            "why": "dm", "where": { "kind": "dm" },
            "text": "is the deploy of acme broken?",
            "attachments": [{ "name": "log.txt", "kind": "file" }],
            "at": 1_700_000_000_000_i64,
            "earlier": [{ "message_ref": "1", "from": { "id": "U0ADA", "label": "Ada", "me": true },
                          "text": "hi", "at": 1 }]
        });
        let message: InboundMessage = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(message.why, Some(InboundWhy::Dm));
        assert_eq!(message.place.as_ref().unwrap().kind, InboundWhereKind::Dm);
        assert!(!message.from.me);
        assert!(message.earlier[0].from.me);
        assert_eq!(serde_json::to_value(&message).unwrap(), wire);
        // The person's own answer: `me`, no `why`.
        let mine: InboundMessage = serde_json::from_value(serde_json::json!({
            "contract": 1, "channel": "email", "thread_ref": "<a@x>", "message_ref": "<b@x>",
            "from": { "id": "ada@demo.test", "label": "Ada", "me": true },
            "text": "on it", "at": 2
        }))
        .unwrap();
        assert!(mine.from.me && mine.why.is_none() && mine.earlier.is_empty());
    }

    #[test]
    fn an_inbound_reply_answers_sent_or_refused_with_a_reason() {
        let sent: InboundReplyResponse =
            serde_json::from_value(serde_json::json!({ "message_ref": "m2", "at": 3 })).unwrap();
        assert_eq!(
            sent,
            InboundReplyResponse::Sent {
                message_ref: "m2".into(),
                at: 3
            }
        );
        let refused = InboundReplyResponse::refused(InboundRefusalReason::WindowClosed);
        let wire = serde_json::to_value(&refused).unwrap();
        assert_eq!(
            wire,
            serde_json::json!({ "refused": { "reason": "window_closed" } })
        );
        assert_eq!(
            serde_json::from_value::<InboundReplyResponse>(wire).unwrap(),
            refused
        );
        let request: InboundReplyRequest =
            serde_json::from_value(serde_json::json!({ "thread_ref": "c:1", "text": "yes" }))
                .unwrap();
        assert_eq!(request.in_reply_to, None);
    }

    #[test]
    fn a_message_nobody_took_is_reported_again_and_one_that_cannot_be_read_is_not() {
        let remote = |code: &str| Error::Remote {
            code: code.into(),
            message: String::new(),
            stacktrace: None,
        };
        for error in [
            Error::Timeout,
            Error::NotConnected,
            remote("function_not_found"),
        ] {
            assert!(unreachable(&error) && report_again(&error), "{error}");
        }
        // The control plane answered: it is up, and does not know the channel yet.
        assert!(!unreachable(&remote("forbidden")) && report_again(&remote("forbidden")));
        assert!(report_again(&remote("database_error")));
        assert!(!report_again(&remote("invalid_request")));
    }

    #[test]
    fn an_item_has_only_the_closed_list_of_keys() {
        let item = ChannelItem {
            contract: CHANNEL_CONTRACT,
            item_ref: "r_1".into(),
            machine: "Work laptop".into(),
            project: None,
            kind: "approval".into(),
            severity: "warning".into(),
            who: "Agent session".into(),
            asks: None,
            function_id: Some("github::pr::create".into()),
            question: None,
            actions: vec![ChannelAction {
                id: "approve".into(),
                label: "Approve".into(),
            }],
            created_at: 1,
        };
        let json = serde_json::to_value(&item).unwrap();
        let mut keys: Vec<&str> = json
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            [
                "actions",
                "contract",
                "created_at",
                "function_id",
                "item_ref",
                "kind",
                "machine",
                "project",
                "severity",
                "who"
            ]
        );
    }
}
