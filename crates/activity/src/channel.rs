//! The attention channel contract (company view §1.7): how a messaging worker
//! (Slack, Telegram, WhatsApp, e-mail) carries "needs you" to the person and
//! brings their answer back.
//!
//! The control plane decides when to deliver, what goes (only a
//! [`ChannelItem`], a closed list of keys) and who may answer. The worker only
//! carries the item, and says who answered the way the platform authenticated
//! them. A worker becomes a channel by registering `<c>::attention::deliver`
//! (with the [`ChannelManifest`] in its metadata) and `<c>::attention::withdraw`;
//! the control plane finds it the way it finds providers. Both functions run
//! only for the control-plane worker ([`crate::CallerCheck`]).
//!
//! The worker calls back `control-plane::channels::pair` when a message that
//! came in through the platform's authenticated entry carries a pairing code,
//! and `control-plane::channels::reply` when the person presses a button or
//! answers an item. The control plane checks the caller is the worker that
//! registers the channel's `deliver`.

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
/// What a channel worker calls when a message carries a pairing code.
pub const PAIR_FN: &str = "control-plane::channels::pair";
/// What a channel worker calls when the person answers an item.
pub const REPLY_FN: &str = "control-plane::channels::reply";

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
    /// How the person sends the pairing code: `dm`, `message` or `email`.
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

/// The only thing a channel receives. The control plane builds it from a
/// closed list of keys: never an activity's name, a path, arguments or output.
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
    /// `approved`, `denied`, `answered`, `dismissed` or `closed`.
    pub outcome: String,
    /// `console`, `iii_cloud`, `slack`, `telegram`, ... where it was resolved.
    #[serde(rename = "where")]
    pub resolved_in: String,
    /// The option the person chose, sent only to the channel where they
    /// answered and only when it is set to `answer`, so the message can say
    /// "You answered <answer>".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WithdrawResponse {}

/// Who wrote, as the platform authenticated them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PairSender {
    pub id: String,
    /// What the Console shows next to the channel ("@ana", a masked address).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// The input of `control-plane::channels::pair`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PairRequest {
    pub channel: String,
    pub code: String,
    pub sender: PairSender,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PairResponse {
    pub paired: bool,
    /// The machine's name, for the confirmation the worker sends back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine_name: Option<String>,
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

/// Who answered: `verified` is the worker's word that the platform proved it
/// (a signed payload, `from.id`, an HMAC webhook, DKIM aligned with `From`
/// plus `In-Reply-To` of the delivery).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReplySender {
    pub id: String,
    pub verified: bool,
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
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReplyResponse {
    /// `applied` or `refused`.
    pub result: String,
    /// Why it was refused: the worker answers in the channel without naming the item.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StatusResponse {
    /// The worker can deliver now (configured and connected).
    pub ready: bool,
    /// The workspace or account it sends from ("Acme", "bot@acme.dev").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<ChannelWindow>,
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

/// The shape of a pairing code: `iii-` and two groups of four letters or digits.
pub fn is_pairing_code(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == 13
        && text[..4].eq_ignore_ascii_case("iii-")
        && bytes[8] == b'-'
        && bytes[4..8]
            .iter()
            .chain(&bytes[9..13])
            .all(u8::is_ascii_alphanumeric)
}

/// The first pairing code in a message, normalized (`iii-` and upper case).
pub fn find_pairing_code(text: &str) -> Option<String> {
    text.split(|c: char| c.is_whitespace() || matches!(c, '`' | '"' | '\'' | '<' | '>' | '*'))
        .map(|word| word.trim_matches(|c: char| matches!(c, '.' | ',' | ';' | ':' | '!' | '?')))
        .find(|word| is_pairing_code(word))
        .map(|code| format!("iii-{}", code[4..].to_ascii_uppercase()))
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

/// Calls `control-plane::channels::reply`.
pub async fn reply(iii: &IIIClient, request: &ChannelReply) -> Result<ReplyResponse, Error> {
    call(iii, REPLY_FN, request).await
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn a_pairing_code_is_found_in_a_message_whatever_its_case() {
        assert!(is_pairing_code("iii-AB12-CD34"));
        assert!(!is_pairing_code("iii-AB12CD34"));
        assert!(!is_pairing_code("iii-AB1-CD345"));
        assert_eq!(
            find_pairing_code("here it is: iii-ab12-cd34."),
            Some("iii-AB12-CD34".into())
        );
        assert_eq!(
            find_pairing_code("`III-XY99-ZZ00`"),
            Some("iii-XY99-ZZ00".into())
        );
        assert_eq!(find_pairing_code("no code in here"), None);
    }

    #[test]
    fn the_withdraw_request_says_where_in_the_documented_key() {
        let request = WithdrawRequest {
            item_ref: "r_1".into(),
            outcome: "approved".into(),
            resolved_in: "console".into(),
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
    fn an_item_has_only_the_closed_list_of_keys() {
        let item = ChannelItem {
            contract: CHANNEL_CONTRACT,
            item_ref: "r_1".into(),
            machine: "Work laptop".into(),
            project: None,
            kind: "approval".into(),
            severity: "warning".into(),
            who: "Agent session".into(),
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
